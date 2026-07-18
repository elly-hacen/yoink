use crate::options::{CopyOptions, OverwriteMode};
use crate::YoinkError;
use progress::scan_spinner;
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub mod copy_op;
pub mod move_op;
pub mod progress;

/// Remove a destination path (file, directory, or symlink).
fn remove_dest(dest: &Path) -> Result<(), YoinkError> {
    // A symlink to a directory should be removed as a link, not as the
    // target directory.
    if dest.symlink_metadata()?.is_dir() {
        fs::remove_dir_all(dest)?;
    } else {
        fs::remove_file(dest)?;
    }
    Ok(())
}

/// Shared validation for both copy and move operations.
/// Returns (resolved_dest, parent_dir) on success.
pub fn validate_file_op(
    src: &Path,
    dest: &Path,
    opts: &CopyOptions,
) -> Result<(PathBuf, PathBuf), YoinkError> {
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
        && dest.symlink_metadata().map(|m| m.is_symlink()).unwrap_or(false);

    // A trailing separator or existing directory means copy into that directory.
    // With force, a file source can replace an existing directory target.
    let dest_is_dir = dest.is_dir();
    let explicit_slash = explicit_dir_intent(dest);
    let has_slash = !no_deref_link
        && (explicit_slash
            || (dest_is_dir && !(opts.overwrite == OverwriteMode::Force && !src.is_dir())));

    let dest = if has_slash {
        // Do not create the directory here. Validation below handles parents
        // after all path checks.
        let filename = src.file_name().ok_or(YoinkError::InvalidPath {
            path: src.to_string_lossy().to_string(),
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
    if dest.is_dir() {
        if let Ok(abs_dest) = fs::canonicalize(&dest) {
            if canonicalize_lenient(src).starts_with(&abs_dest) {
                return Err(YoinkError::SourceIsDestination {
                    path: src.to_path_buf(),
                });
            }
        }
    }

    // 2. Resolve dest parent
    let parent = resolve_dest_parent(&dest)?;

    // 3. Parent exists and is a directory?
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
    if dest.symlink_metadata().is_ok() {
        match opts.overwrite {
            OverwriteMode::NoClobber => {
                return Err(YoinkError::DestinationExists {
                    src: src.to_path_buf(),
                    dest: dest.clone(),
                });
            }
            OverwriteMode::Force => {
                remove_dest(&dest)?;
            }
            OverwriteMode::Interactive => {
                if opts.confirm_overwrite(&dest) {
                    remove_dest(&dest)?;
                } else {
                    return Err(YoinkError::Cancelled);
                }
            }
        }
    }

    Ok((dest, parent))
}

/// Walk a directory and sum all file sizes, showing a spinner.
pub fn scan_dir_size(dir: &Path) -> Result<u64, YoinkError> {
    let dir_name = dir
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();

    let spinner = scan_spinner(&format!("Scanning {}...", dir_name));
    let mut total: u64 = 0;
    let mut file_count: u64 = 0;
    for entry in WalkDir::new(dir) {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                // Clear the spinner before printing the walk error.
                spinner.finish_and_clear();
                return Err(e.into());
            }
        };
        if entry.file_type().is_file() {
            total += entry.metadata().map(|m| m.len()).unwrap_or(0);
            file_count += 1;
            if file_count % 10_000 == 0 {
                spinner.set_message(format!("Scanning {}... {} files", dir_name, file_count));
            }
        }
    }
    spinner.finish_and_clear();
    Ok(total)
}

/// Like fs::canonicalize, but works for paths that do not exist yet.
/// Canonicalizes the deepest existing ancestor, then appends missing parts.
///
/// Example: "/tmp/real/missing/file.txt" where only /tmp/real exists
/// becomes canonicalize("/tmp/real") + "missing/file.txt"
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

/// True when the user wrote a trailing separator, for example "dest/".
/// That means directory intent even when the path is missing.
pub fn explicit_dir_intent(path: &Path) -> bool {
    // Use is_separator so Windows accepts "/" too.
    path.as_os_str()
        .to_string_lossy()
        .chars()
        .last()
        .map(std::path::is_separator)
        .unwrap_or(false)
}

fn resolve_dest_parent(dest: &Path) -> Result<PathBuf, YoinkError> {
    match dest.parent() {
        Some(p) if p.as_os_str().is_empty() => Ok(PathBuf::from(".")),
        Some(p) => Ok(p.to_path_buf()),
        None => Err(YoinkError::InvalidPath {
            path: dest.to_string_lossy().to_string(),
        }),
    }
}
