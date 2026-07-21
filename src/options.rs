//! Behavior flags shared by the copy and move engines, mapped 1:1 from the
//! CLI flags.

use std::io::{self, Write};
use std::path::Path;

/// What to do when the destination already exists.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OverwriteMode {
    /// Default: error if destination exists
    NoClobber,
    /// -f: remove destination and overwrite
    Force,
    /// -i: prompt user before overwriting
    Interactive,
}

/// How symlinks encountered during a copy are treated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SymlinkMode {
    /// -P (default): don't follow symlinks, copy them as symlinks
    NoFollow,
    /// -H: follow symlinks on command line args only
    FollowCmdLine,
    /// -L: follow all symlinks
    FollowAll,
}

/// Behavior flags for a copy or move operation.
///
/// [`Default`] matches running the CLI with no flags: refuse overwrites,
/// copy symlinks as links, follow no special modes.
#[derive(Debug, Clone)]
pub struct CopyOptions {
    /// What to do when the destination already exists (`-f`/`-i`/default).
    pub overwrite: OverwriteMode,
    /// `-v`: print each source -> dest pair to stderr.
    pub verbose: bool,
    /// `-P`: preserve timestamps and ownership (and ACLs on the kernel path).
    pub preserve: bool,
    /// `-L`/`--follow-cli`/default: symlink traversal during copies.
    pub symlink_mode: SymlinkMode,
    /// `-s`: create symlinks to the sources instead of copying.
    pub create_symlinks: bool,
    /// `-l`: hard-link files instead of copying.
    pub create_hardlinks: bool,
    /// `-x`: stay on the source filesystem during directory walks.
    pub no_cross_mount: bool,
    /// `-X`: skip extended attributes (disables the CoW and kernel engines).
    pub skip_xattrs: bool,
    /// `-S`: preserve holes in sparse files.
    pub preserve_sparse: bool,
    /// `-p`: create missing destination parent directories.
    pub parents: bool,
    /// `-H`: report sizes in human-readable units.
    pub human: bool,
    /// `--no-deref`: replace a destination symlink itself, not its target.
    pub no_follow_target: bool,
    /// fsync the destination after writing. Cross-device move enables this
    /// before deleting the source.
    pub sync: bool,
}

impl Default for CopyOptions {
    fn default() -> Self {
        Self {
            overwrite: OverwriteMode::NoClobber,
            verbose: false,
            preserve: false,
            symlink_mode: SymlinkMode::NoFollow,
            create_symlinks: false,
            create_hardlinks: false,
            no_cross_mount: false,
            skip_xattrs: false,
            preserve_sparse: false,
            parents: false,
            human: false,
            no_follow_target: false,
            sync: false,
        }
    }
}

impl CopyOptions {
    /// Prompt before overwrite. Only exact "y" or "yes" confirms.
    /// The prompt must say what really happens: replacing a directory
    /// deletes its whole tree, not just one file.
    pub fn confirm_overwrite(&self, path: &Path, is_dir: bool) -> bool {
        if self.overwrite != OverwriteMode::Interactive {
            return self.overwrite == OverwriteMode::Force;
        }
        if is_dir {
            eprint!("recursively replace directory {}? (y/n) ", path.display());
        } else {
            eprint!("overwrite {}? (y/n) ", path.display());
        }
        io::stderr().flush().ok();
        let mut input = String::new();
        if io::stdin().read_line(&mut input).is_ok() {
            // Do not accept words like "yellow" as yes.
            let answer = input.trim().to_lowercase();
            answer == "y" || answer == "yes"
        } else {
            false
        }
    }
}
