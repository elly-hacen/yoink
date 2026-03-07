use super::copy_op::copy_file;
use crate::YoinkError;
use std::{fs, path::Path};

pub fn move_file(src: &Path, dest: &Path) -> Result<u64, YoinkError> {
    // 1. Source exists?
    if !src.exists() {
        return Err(YoinkError::NotFound {
            path: src.to_path_buf(),
        });
    }

    // 2. Get dest parent directory
    let parent = match dest.parent() {
        Some(path) if path.as_os_str().is_empty() => Path::new("."),
        Some(path) => path,
        None => {
            return Err(YoinkError::InvalidPath {
                path: dest.to_string_lossy().to_string(),
            });
        }
    };

    // 4. Dest parent exists?
    if !parent.exists() {
        return Err(YoinkError::DestinationNotFound {
            directory: parent.to_path_buf(),
        });
    }

    // 5. Dest file does NOT exist?
    if dest.exists() {
        return Err(YoinkError::DestinationExists {
            src: src.to_path_buf(),
            dest: dest.to_path_buf(),
        });
    }

    match fs::rename(src, dest) {
        Ok(()) => Ok(0),
        Err(e) => {
            if e.raw_os_error() == Some(18) {
                // EXDEV: cross-device - fallback to copy + delete
                let bytes = copy_file(src, dest)?;
                if src.is_dir() {
                    fs::remove_dir_all(src)?;
                } else {
                    fs::remove_file(src)?;
                }
                Ok(bytes)
            } else {
                Err(YoinkError::Io(e))
            }
        }
    }
}
