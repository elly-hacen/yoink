//! Shared operation plumbing: destination planning, overwrite policy, and
//! path helpers used by both the copy and move engines.

use crate::YoinkError;
use crate::options::{CopyOptions, OverwriteMode};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub mod copy_op;
pub mod move_op;
pub mod progress;

/// What to do about an existing destination. Decided during validation but
/// executed by the operation at the latest safe moment (after the source is
/// open and verified), so a failed operation cannot destroy the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverwritePlan {
    /// Nothing exists at the destination path.
    Fresh,
    /// Something exists and the overwrite mode allows replacing it. The
    /// operation must call `remove_dest` before creating the destination.
    RemoveFirst,
}

/// Remove a destination path (file, directory, or symlink).
pub(crate) fn remove_dest(dest: &Path) -> Result<(), YoinkError> {
    // A symlink to a directory should be removed as a link, not as the
    // target directory.
    if dest.symlink_metadata()?.is_dir() {
        fs::remove_dir_all(dest)?;
    } else {
        fs::remove_file(dest)?;
    }
    Ok(())
}

/// Resolve and validate a copy or move: returns the real destination path
/// and the [`OverwritePlan`] for anything already there.
///
/// Never removes the destination itself; executing the plan is the
/// operation's job, at the latest safe moment. With `-p` this creates
/// missing destination parents, and with `-i` it prompts the user.
///
/// # Errors
///
/// Missing or unreadable sources, self-copy aliases (`./x` vs `x`, hard
/// links, case-insensitive matches), a source nested in the destination or
/// vice versa, missing parents without `-p`, refused overwrites, and
/// directory/non-directory replacement mismatches.
pub fn plan_file_op(
    src: &Path,
    dest: &Path,
    opts: &CopyOptions,
) -> Result<(PathBuf, OverwritePlan), YoinkError> {
    // Use symlink_metadata so broken symlinks are still valid source entries.
    // Permission failures are not the same as "not found".
    if let Err(e) = src.symlink_metadata() {
        return Err(match e.kind() {
            io::ErrorKind::NotFound => YoinkError::NotFound {
                path: src.to_path_buf(),
            },
            io::ErrorKind::PermissionDenied => YoinkError::PermissionDenied {
                path: src.to_path_buf(),
                operation: "stat",
            },
            _ => YoinkError::Io(e),
        });
    }

    // With --no-deref, replace the destination symlink itself.
    let no_deref_link = opts.no_follow_target
        && dest
            .symlink_metadata()
            .map(|m| m.is_symlink())
            .unwrap_or(false);

    // A trailing separator or existing directory means copy into that
    // directory. This holds under force too: replacing a whole directory
    // with a file is refused below, matching cp.
    let dest_is_dir = dest.is_dir();
    let explicit_slash = has_explicit_dir_intent(dest);
    let has_slash = !no_deref_link && (explicit_slash || dest_is_dir);

    let dest = if has_slash {
        // Do not create the directory here. Validation below handles parents
        // after all path checks.
        let filename = src.file_name().ok_or(YoinkError::InvalidPath {
            path: src.to_path_buf(),
        })?;
        dest.join(filename)
    } else {
        dest.to_path_buf()
    };

    // Detect aliases of the same file, not just identical strings.
    // This catches ./file vs file, hard links, case-insensitive paths, and
    // symlinks before force can delete the source.
    // same_file needs both paths to exist. If stat fails, propagate the error.
    let same_file = src == dest || (dest.exists() && same_file::is_same_file(src, &dest)?);
    if same_file {
        return Err(YoinkError::SourceIsDestination {
            path: src.to_path_buf(),
        });
    }

    // Reject copying a directory into itself, including into a missing child path.
    if src.is_dir() {
        let abs_src = fs::canonicalize(src)?;
        if canonicalize_lenient(&dest).starts_with(&abs_src) {
            return Err(YoinkError::SourceIsDestination {
                path: src.to_path_buf(),
            });
        }
    }

    // Force-replacing an existing directory would delete a source nested inside it.
    if dest.is_dir()
        && let Ok(abs_dest) = fs::canonicalize(&dest)
        && canonicalize_lenient(src).starts_with(&abs_dest)
    {
        return Err(YoinkError::SourceIsDestination {
            path: src.to_path_buf(),
        });
    }

    let parent = resolve_dest_parent(&dest)?;

    if parent.exists() && !parent.is_dir() {
        return Err(YoinkError::NotADirectory {
            file: parent.clone(),
        });
    }
    if !parent.exists() {
        if opts.parents {
            fs::create_dir_all(&parent)?;
        } else {
            return Err(YoinkError::ParentNotFound {
                directory: parent.clone(),
            });
        };
    }

    // Use symlink_metadata so dangling symlinks still count as existing destinations.
    let mut plan = OverwritePlan::Fresh;
    if let Ok(dest_meta) = dest.symlink_metadata() {
        // is_dir is true only for a real directory at the final path; a
        // symlink to a directory reports as a symlink and is replaced as one.
        let dest_entry_is_dir = dest_meta.is_dir();
        match opts.overwrite {
            OverwriteMode::NoClobber => {
                return Err(YoinkError::DestinationExists {
                    src: src.to_path_buf(),
                    dest: dest.clone(),
                });
            }
            OverwriteMode::Force | OverwriteMode::Interactive => {
                // cp semantics: never replace a directory with a non-directory
                // or a regular file with a directory. Symlink destinations
                // stay replaceable as links.
                if dest_entry_is_dir && !src.is_dir() {
                    return Err(YoinkError::OverwriteDirWithNonDir {
                        src: src.to_path_buf(),
                        dest: dest.clone(),
                    });
                }
                if dest_meta.is_file() && src.is_dir() {
                    return Err(YoinkError::OverwriteNonDirWithDir {
                        src: src.to_path_buf(),
                        dest: dest.clone(),
                    });
                }
                if opts.overwrite == OverwriteMode::Interactive
                    && !opts.confirm_overwrite(&dest, dest_entry_is_dir)
                {
                    return Err(YoinkError::Cancelled);
                }
                plan = OverwritePlan::RemoveFirst;
            }
        }
    }

    Ok((dest, plan))
}

/// Like `fs::canonicalize`, but works for paths that do not exist yet.
/// Canonicalizes the deepest existing ancestor, then appends missing parts.
///
/// Example: `/tmp/real/missing/file.txt` where only `/tmp/real` exists
/// becomes `canonicalize("/tmp/real")` + `missing/file.txt`.
fn canonicalize_lenient(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        // For relative paths, the final ancestor is "", which means cwd.
        let probe = if ancestor.as_os_str().is_empty() {
            Path::new(".")
        } else {
            ancestor
        };
        if let Ok(canon) = fs::canonicalize(probe) {
            let missing = path.strip_prefix(ancestor).unwrap_or(path);
            return canon.join(missing);
        }
    }
    path.to_path_buf()
}

/// True when the user wrote a trailing separator, for example `dest/`.
/// That means directory intent even when the path is missing.
///
/// # Examples
///
/// ```
/// use std::path::Path;
/// use yoink::operations::has_explicit_dir_intent;
///
/// assert!(has_explicit_dir_intent(Path::new("dest/")));
/// assert!(!has_explicit_dir_intent(Path::new("dest")));
/// ```
pub fn has_explicit_dir_intent(path: &Path) -> bool {
    // Separators are ASCII in every OsStr encoding, so the last byte is
    // enough; no lossy String of the whole path needed.
    match path.as_os_str().as_encoded_bytes().last() {
        Some(b'/') => true,
        #[cfg(windows)]
        Some(b'\\') => true,
        _ => false,
    }
}

/// The directory that must exist for `dest` to be created; `.` for bare
/// filenames.
fn resolve_dest_parent(dest: &Path) -> Result<PathBuf, YoinkError> {
    match dest.parent() {
        Some(p) if p.as_os_str().is_empty() => Ok(PathBuf::from(".")),
        Some(p) => Ok(p.to_path_buf()),
        None => Err(YoinkError::InvalidPath {
            path: dest.to_path_buf(),
        }),
    }
}
