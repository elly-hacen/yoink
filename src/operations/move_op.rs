use super::copy_op::copy_file;
use super::{scan_dir_size, validate_file_op};
use crate::{FsProbe, YoinkError};
use nix::libc::EXDEV;
use std::{fs, path::Path};

pub fn move_file(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    parents: bool,
) -> Result<u64, YoinkError> {
    let (dest, _parent) = validate_file_op(src, dest, parents)?;

    match fs::rename(src, &dest) {
        Ok(()) => {
            if dest.is_dir() {
                Ok(scan_dir_size(&dest)?)
            } else {
                Ok(fs::metadata(&dest)?.len())
            }
        }
        Err(e) => {
            if e.raw_os_error() == Some(EXDEV) {
                // EXDEV: cross-device - fallback to copy + delete
                let bytes = copy_file(src, &dest, probe, false)?;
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
