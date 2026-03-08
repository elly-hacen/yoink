use crate::YoinkError;
use progress::scan_spinner;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub mod copy_op;
pub mod move_op;
pub mod progress;

/// Shared validation for both copy and move operations.
/// Returns (resolved_dest, parent_dir) on success.
pub fn validate_file_op(src: &Path, dest: &Path) -> Result<(PathBuf, PathBuf), YoinkError> {
    // 0. If dest is an existing directory, append src's filename
    let dest = if dest.is_dir() {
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

    // 2. Source exists?
    if !src.exists() {
        return Err(YoinkError::NotFound {
            path: src.to_path_buf(),
        });
    }

    // 3. Resolve dest parent
    let parent = resolve_dest_parent(&dest)?;

    // 4. Parent exists?
    if !parent.exists() {
        return Err(YoinkError::DestinationNotFound {
            directory: parent.clone(),
        });
    }

    // 5. Dest doesn't already exist?
    if dest.exists() {
        return Err(YoinkError::DestinationExists {
            src: src.to_path_buf(),
            dest: dest.clone(),
        });
    }

    Ok((dest, parent))
}

/// Walk a directory and sum all file sizes, showing a spinner.
pub fn scan_dir_size(dir: &Path) -> Result<u64, YoinkError> {
    let dir_name = dir.file_name().unwrap_or_default().to_string_lossy().to_string();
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
