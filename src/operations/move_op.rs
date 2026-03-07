use super::copy_op::copy_file;
use super::validate_file_op;
use crate::{FsProbe, YoinkError};
use nix::libc::EXDEV; // 18
use std::{fs, path::Path};

pub fn move_file(src: &Path, dest: &Path, probe: &dyn FsProbe) -> Result<u64, YoinkError> {
    let (dest, _parent) = validate_file_op(src, dest)?;

    let src_size = fs::metadata(src)?.len();

    match fs::rename(src, &dest) {
        Ok(()) => Ok(src_size),
        Err(e) => {
            if e.raw_os_error() == Some(EXDEV) {
                // EXDEV: cross-device - fallback to copy + delete
                let bytes = copy_file(src, &dest, probe)?;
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
