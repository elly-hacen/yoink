use std::io::{self, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OverwriteMode {
    /// Default: error if destination exists
    NoClobber,
    /// -f: remove destination and overwrite
    Force,
    /// -i: prompt user before overwriting
    Interactive,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SymlinkMode {
    /// -P (default): don't follow symlinks, copy them as symlinks
    NoFollow,
    /// -H: follow symlinks on command line args only
    FollowCmdLine,
    /// -L: follow all symlinks
    FollowAll,
}

#[derive(Debug, Clone)]
pub struct CopyOptions {
    pub overwrite: OverwriteMode,
    pub verbose: bool,
    pub preserve: bool,
    pub symlink_mode: SymlinkMode,
    pub create_symlinks: bool,
    pub create_hardlinks: bool,
    pub no_cross_mount: bool,
    pub skip_xattrs: bool,
    pub preserve_sparse: bool,
    pub parents: bool,
    pub human: bool,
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
