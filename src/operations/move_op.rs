//! Move: a rename fast path with a copy-and-delete fallback when the
//! destination is on a different device.

use super::copy_op::copy_with_plan;
use super::{OverwritePlan, plan_file_op, remove_dest};
use crate::options::CopyOptions;
use crate::{FsProbe, YoinkError};
use std::{fs, io, path::Path};

/// Move `src` to `dest`.
///
/// Returns the moved size in bytes, or `None` when the move was a
/// directory rename (walking a renamed tree just to report a size would
/// turn an O(1) operation into O(files)).
///
/// # Errors
///
/// Planning failures (see [`plan_file_op`]), rename and copy I/O errors,
/// and [`YoinkError::MoveIncomplete`] when a cross-device fallback could
/// not copy every entry — the source is left in place in that case.
pub fn move_path(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<Option<u64>, YoinkError> {
    let (dest, plan) = plan_file_op(src, dest, opts)?;

    if opts.verbose {
        eprintln!("{} -> {}", src.display(), dest.display());
    }

    // Try the rename first, even when the plan says an existing dest must
    // go: rename replaces files atomically on its own, and clearing the
    // dest before knowing the rename can happen at all (cross-device!)
    // would destroy it for nothing. Only a directory dest blocks rename;
    // remove it and retry once.
    let mut rename_result = fs::rename(src, &dest);
    if let Err(e) = &rename_result
        && plan == OverwritePlan::RemoveFirst
        && rename_blocked_by_dest(e)
    {
        remove_dest(&dest)?;
        rename_result = fs::rename(src, &dest);
    }

    match rename_result {
        Ok(()) => {
            // The move already succeeded, so size reporting is best-effort.
            // symlink_metadata counts a moved symlink itself, not its target.
            match dest.symlink_metadata() {
                Ok(meta) if meta.is_dir() => Ok(None),
                Ok(meta) => Ok(Some(meta.len())),
                Err(_) => Ok(None),
            }
        }
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            // Cross-device moves fall back to copy plus delete.
            // Sync first so a crash cannot lose the source and destination.
            let sync_opts = CopyOptions {
                sync: true,
                ..opts.clone()
            };
            let outcome = copy_with_plan(src, &dest, plan, probe, &sync_opts)?;

            // Entries the copy skipped (special files, -x filtering) still
            // live only in the source. Deleting it would destroy them, and
            // remove_dir_all would even descend into mount points that -x
            // excluded. Keep the source and report instead.
            if outcome.skipped > 0 {
                return Err(YoinkError::MoveIncomplete {
                    src: src.to_path_buf(),
                    dest,
                    skipped: outcome.skipped,
                });
            }

            // If src is a symlink to a directory, remove only the link.
            if src.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(src)?;
            } else {
                fs::remove_file(src)?;
            }
            Ok(outcome.bytes)
        }
        Err(e) => Err(YoinkError::Io(e)),
    }
}

/// Rename errors caused by the destination already existing (only a
/// directory dest blocks rename; files are replaced atomically).
fn rename_blocked_by_dest(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::AlreadyExists
            | io::ErrorKind::IsADirectory
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::DirectoryNotEmpty
    )
}
