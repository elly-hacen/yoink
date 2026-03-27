use crate::options::{CopyOptions, OverwriteMode, SymlinkMode};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "yoink", about = "Smarter, faster cp & mv -- CoW cloning")]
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
    #[arg(short = 'f', long = "force")]
    pub force: bool,

    /// Prompt before overwriting
    #[arg(short = 'i', long = "interactive")]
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
    #[arg(short = 's', long = "symlink")]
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
    #[arg(long = "follow-cli")]
    pub follow_cli_symlinks: bool,

    /// Follow all symlinks (with directory copy)
    #[arg(short = 'L', long = "follow")]
    pub follow_all_symlinks: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

impl Cli {
    /// Build CopyOptions from parsed CLI flags. Last flag wins for conflicts.
    pub fn to_options(&self) -> CopyOptions {
        let overwrite = if self.interactive {
            OverwriteMode::Interactive
        } else if self.force {
            OverwriteMode::Force
        } else {
            OverwriteMode::NoClobber
        };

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
        };

        // -a (archive) implies preserve + NoFollow
        if self.archive {
            opts.preserve = true;
            opts.symlink_mode = SymlinkMode::NoFollow;
        }

        opts
    }
}

#[derive(Subcommand)]
pub enum Commands {
    /// Paste clipboard contents to current directory
    /// Supports: 0 1 2, 0,1,2, 0..3, ..3
    Paste {
        /// Index expressions (e.g. 0,1 0..3 ..3)
        indexes: Vec<String>,
    },

    /// List files in clipboard
    List,

    /// Clear the clipboard
    Clear,
}

pub fn bin_name() -> String {
    std::env::args()
        .next()
        .and_then(|arg| {
            Path::new(&arg)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
        })
        .unwrap_or_else(|| "yoink".to_string())
}

/// Parse index expressions into a flat Vec<usize>
/// Supports: "0" "1,2,3" "0..3" "..3"
pub fn parse_indexes(args: &[String]) -> Result<Vec<usize>, String> {
    let mut result = Vec::new();
    for arg in args {
        for part in arg.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(range) = part.strip_prefix("..") {
                // ..3 -> 0,1,2,3
                let end: usize = range.parse().map_err(|_| format!("invalid index: {}", part))?;
                result.extend(0..=end);
            } else if part.contains("..") {
                // 0..3 -> 0,1,2,3
                let parts: Vec<&str> = part.split("..").collect();
                if parts.len() != 2 {
                    return Err(format!("invalid range: {}", part));
                }
                let start: usize = parts[0].parse().map_err(|_| format!("invalid index: {}", parts[0]))?;
                let end: usize = parts[1].parse().map_err(|_| format!("invalid index: {}", parts[1]))?;
                result.extend(start..=end);
            } else {
                // single number
                let idx: usize = part.parse().map_err(|_| format!("invalid index: {}", part))?;
                result.push(idx);
            }
        }
    }
    Ok(result)
}
