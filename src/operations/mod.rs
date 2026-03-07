use crate::YoinkError;
use std::path::{Path, PathBuf};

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

fn resolve_dest_parent(dest: &Path) -> Result<PathBuf, YoinkError> {
    match dest.parent() {
        Some(p) if p.as_os_str().is_empty() => Ok(PathBuf::from(".")),
        Some(p) => Ok(p.to_path_buf()),
        None => Err(YoinkError::InvalidPath {
            path: dest.to_string_lossy().to_string(),
        }),
    }
}
