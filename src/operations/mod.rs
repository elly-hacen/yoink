use crate::options::{CopyOptions, OverwriteMode};
use crate::YoinkError;
use progress::scan_spinner;
use std::{
    fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub mod copy_op;
pub mod move_op;
pub mod progress;

/// Remove a destination path (file or directory).
fn remove_dest(dest: &Path) -> Result<(), YoinkError> {
    if dest.is_dir() {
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
    // exists() follows symlinks — broken symlinks return false. Check the link itself too.
    if !src.exists() && !src.symlink_metadata().is_ok() {
        return Err(YoinkError::NotFound {
            path: src.to_path_buf(),
        });
    }

    // dest ends with "/" or is an existing dir -> append source filename
    // Exception: with force, if src is a file and dest is a dir, replace the dir entirely
    let dest_is_dir = dest.is_dir();
    let explicit_slash = dest
        .as_os_str()
        .to_string_lossy()
        .ends_with(std::path::MAIN_SEPARATOR);
    let has_slash = explicit_slash || (dest_is_dir && !(opts.overwrite == OverwriteMode::Force && !src.is_dir()));

    let dest = if has_slash {
        if !dest.is_dir() {
            let dir_path = dest.to_path_buf();
            if opts.parents {
                fs::create_dir_all(&dir_path)?;
            } else {
                return Err(YoinkError::ParentNotFound {
                    directory: dir_path,
                });
            }
        }
        let filename = src.file_name().ok_or(YoinkError::InvalidPath {
            path: src.to_string_lossy().to_string(),
        })?;
        dest.join(filename)
    } else {
        dest.to_path_buf()
    };

    // 1. src == dest?
    if src == dest {
        return Err(YoinkError::SourceIsDestination {
            path: src.to_path_buf(),
        });
    }

    // dest inside src? (e.g. cp dir dir/sub/copy — would recurse forever)
    if src.is_dir() {
        if let (Ok(abs_src), Ok(abs_dest)) = (fs::canonicalize(src), dest.parent().map(|p| {
            if p.exists() { fs::canonicalize(p).map(|cp| cp.join(dest.file_name().unwrap_or_default())) }
            else { Ok(dest.to_path_buf()) }
        }).unwrap_or(Ok(dest.to_path_buf()))) {
            if abs_dest.starts_with(&abs_src) {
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

    // 4. Handle existing destination based on overwrite mode
    if dest.exists() {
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
        let entry = entry?;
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

fn resolve_dest_parent(dest: &Path) -> Result<PathBuf, YoinkError> {
    match dest.parent() {
        Some(p) if p.as_os_str().is_empty() => Ok(PathBuf::from(".")),
        Some(p) => Ok(p.to_path_buf()),
        None => Err(YoinkError::InvalidPath {
            path: dest.to_string_lossy().to_string(),
        }),
    }
}
