//! Command-line surface: flag parsing, subcommands, index expressions, and
//! the `argv[0]` alias detection that makes `yx` mean move.

use crate::options::{CopyOptions, OverwriteMode, SymlinkMode};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

/// Top-level CLI: bare paths stage to the clipboard, `-d` copies or moves.
#[derive(Parser)]
#[command(
    name = "yoink",
    about = "Smarter, faster cp & mv -- CoW cloning",
    args_conflicts_with_subcommands = true
)]
pub struct Cli {
    /// Source file path(s)
    pub src: Vec<PathBuf>,

    /// Destination path
    #[arg(short = 'd', long = "dest")]
    pub dest: Option<PathBuf>,

    /// Move instead of copy
    #[arg(short = 'm', long = "move")]
    pub r#move: bool,

    /// Force overwrite existing files
    #[arg(short = 'f', long = "force", overrides_with = "interactive")]
    pub force: bool,

    /// Prompt before overwriting
    #[arg(short = 'i', long = "interactive", overrides_with = "force")]
    pub interactive: bool,

    /// Show each file as it's copied/moved
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,

    /// Preserve timestamps, permissions, and ownership
    #[arg(short = 'P', long = "preserve")]
    pub preserve: bool,

    /// Show size in human-readable format (KB, MB, GB)
    #[arg(short = 'H', long = "human")]
    pub human: bool,

    /// Create parent directories if they don't exist
    #[arg(short = 'p', long = "parents")]
    pub parents: bool,

    /// Create symbolic links instead of copying
    #[arg(short = 's', long = "symlink", conflicts_with = "create_hardlinks")]
    pub create_symlinks: bool,

    /// Create hard links instead of copying
    #[arg(short = 'l', long = "hardlink")]
    pub create_hardlinks: bool,

    /// Don't cross filesystem boundaries
    #[arg(short = 'x', long = "one-file-system")]
    pub no_cross_mount: bool,

    /// Don't copy extended attributes
    #[arg(short = 'X', long = "no-xattr")]
    pub skip_xattrs: bool,

    /// Archive mode (same as -P --preserve)
    #[arg(short = 'a', long = "archive")]
    pub archive: bool,

    /// Don't follow target symlink (for move)
    #[arg(long = "no-deref")]
    pub no_follow_target: bool,

    /// Preserve holes in sparse files
    #[arg(short = 'S', long = "sparse")]
    pub preserve_sparse: bool,

    /// Follow symlinks on command line only (with directory copy)
    #[arg(long = "follow-cli", overrides_with = "follow_all_symlinks")]
    pub follow_cli_symlinks: bool,

    /// Follow all symlinks (with directory copy)
    #[arg(short = 'L', long = "follow", overrides_with = "follow_cli_symlinks")]
    pub follow_all_symlinks: bool,

    /// Clipboard subcommand, when one was given instead of file arguments.
    #[command(subcommand)]
    pub command: Option<Commands>,
}

/// Resolve the `-f`/`-i` pair into one [`OverwriteMode`]; interactive wins.
fn overwrite_mode(force: bool, interactive: bool) -> OverwriteMode {
    if interactive {
        OverwriteMode::Interactive
    } else if force {
        OverwriteMode::Force
    } else {
        OverwriteMode::NoClobber
    }
}

/// Options for the paste subcommand, which supports a subset of the flags.
pub fn paste_options(
    force: bool,
    interactive: bool,
    verbose: bool,
    preserve: bool,
    human: bool,
) -> CopyOptions {
    CopyOptions {
        overwrite: overwrite_mode(force, interactive),
        verbose,
        preserve,
        human,
        ..CopyOptions::default()
    }
}

impl Cli {
    /// Build CopyOptions from parsed CLI flags. Last flag wins for conflicts.
    pub fn to_options(&self) -> CopyOptions {
        let overwrite = overwrite_mode(self.force, self.interactive);

        let symlink_mode = if self.follow_all_symlinks {
            SymlinkMode::FollowAll
        } else if self.follow_cli_symlinks {
            SymlinkMode::FollowCmdLine
        } else {
            SymlinkMode::NoFollow
        };

        let mut opts = CopyOptions {
            overwrite,
            verbose: self.verbose,
            preserve: self.preserve,
            symlink_mode,
            create_symlinks: self.create_symlinks,
            create_hardlinks: self.create_hardlinks,
            no_cross_mount: self.no_cross_mount,
            skip_xattrs: self.skip_xattrs,
            preserve_sparse: self.preserve_sparse,
            parents: self.parents,
            human: self.human,
            no_follow_target: self.no_follow_target,
            sync: false,
        };

        // Archive mode preserves metadata and copies symlinks as links
        // unless the user explicitly asked to follow them.
        if self.archive {
            opts.preserve = true;
            if !self.follow_all_symlinks && !self.follow_cli_symlinks {
                opts.symlink_mode = SymlinkMode::NoFollow;
            }
        }

        opts
    }
}

/// Clipboard subcommands; they conflict with the positional file arguments.
#[derive(Subcommand)]
pub enum Commands {
    /// Paste clipboard contents to current directory
    /// Supports: 0 1 2, 0,1,2, 0..3, ..3 (ranges are inclusive)
    Paste {
        /// Index expressions (e.g. 0,1 0..3 ..3); ranges include both ends
        indexes: Vec<String>,

        /// Force overwrite existing files
        #[arg(short = 'f', long = "force", overrides_with = "interactive")]
        force: bool,

        /// Prompt before overwriting
        #[arg(short = 'i', long = "interactive", overrides_with = "force")]
        interactive: bool,

        /// Show each file as it's pasted
        #[arg(short = 'v', long = "verbose")]
        verbose: bool,

        /// Preserve timestamps, permissions, and ownership
        #[arg(short = 'P', long = "preserve")]
        preserve: bool,

        /// Show size in human-readable format (KB, MB, GB)
        #[arg(short = 'H', long = "human")]
        human: bool,
    },

    /// List files in clipboard
    List,

    /// Clear the clipboard
    Clear,
}

/// The executable name from `argv[0]`, with a trailing `.exe` stripped.
///
/// The full file name is matched rather than `file_stem`: an alias like
/// `yx.backup` must not behave as `yx`. Non-UTF-8 names convert lossily
/// instead of panicking; a missing `argv[0]` falls back to `yoink`.
pub fn bin_name() -> String {
    std::env::args_os()
        .next()
        .and_then(|arg| {
            let name = Path::new(&arg).file_name()?.to_string_lossy().into_owned();
            let tail = name
                .len()
                .checked_sub(4)
                .and_then(|start| name.get(start..));
            let stripped = match tail {
                // len > 4 so a bare ".exe" keeps its name.
                Some(t) if t.eq_ignore_ascii_case(".exe") && name.len() > 4 => {
                    name[..name.len() - 4].to_string()
                }
                _ => name,
            };
            Some(stripped)
        })
        .unwrap_or_else(|| "yoink".to_string())
}

// Keep range expressions from allocating huge vectors.
const MAX_INDEX: usize = 10_000;

/// Parse clipboard index expressions into a flat list.
///
/// Accepts plain indexes (`0`), comma lists (`1,2,3`), and inclusive
/// ranges with an optional start (`0..3`, `..3`).
///
/// # Errors
///
/// Returns a user-facing message when a part is not a number, a range is
/// inverted, or the expansion would exceed `MAX_INDEX` entries.
///
/// # Examples
///
/// ```
/// use yoink::cli::parse_indexes;
///
/// let indexes = parse_indexes(&["0,2".to_string(), "4..6".to_string()]).unwrap();
/// assert_eq!(indexes, vec![0, 2, 4, 5, 6]);
/// ```
pub fn parse_indexes(args: &[String]) -> Result<Vec<usize>, String> {
    let mut result = Vec::new();
    for arg in args {
        for part in arg.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some((start_str, end_str)) = part.split_once("..") {
                let start: usize = if start_str.is_empty() {
                    0
                } else {
                    start_str
                        .parse()
                        .map_err(|_| format!("invalid index: {}", start_str))?
                };
                let end: usize = end_str
                    .parse()
                    .map_err(|_| format!("invalid index: {}", end_str))?;
                if start > end {
                    return Err(format!("invalid range: {} (start is after end)", part));
                }
                if end > MAX_INDEX {
                    return Err(format!("index too large: {} (max {})", end, MAX_INDEX));
                }
                result.extend(start..=end);
            } else {
                let idx: usize = part
                    .parse()
                    .map_err(|_| format!("invalid index: {}", part))?;
                if idx > MAX_INDEX {
                    return Err(format!("index too large: {} (max {})", idx, MAX_INDEX));
                }
                result.push(idx);
            }
            // Cap the total too, so repeated ranges cannot multiply memory use.
            if result.len() > MAX_INDEX {
                return Err(format!("too many indexes (max {})", MAX_INDEX));
            }
        }
    }
    Ok(result)
}
