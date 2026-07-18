use super::copy_op::copy_file;
use super::{scan_dir_size, validate_file_op};
use crate::options::CopyOptions;
use crate::{FsProbe, YoinkError};
use std::{fs, io, path::Path};

pub fn move_file(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    let (dest, _parent) = validate_file_op(src, dest, opts)?;

    if opts.verbose {
        eprintln!("{} -> {}", src.display(), dest.display());
    }

    match fs::rename(src, &dest) {
        Ok(()) => {
            // The move already succeeded, so size reporting is best-effort.
            // symlink_metadata counts a moved symlink itself, not its target.
            match dest.symlink_metadata() {
                Ok(meta) if meta.is_dir() => Ok(scan_dir_size(&dest).unwrap_or(0)),
                Ok(meta) => Ok(meta.len()),
                Err(_) => Ok(0),
            }
        }
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {
            // Cross-device moves fall back to copy plus delete.
            // Sync first so a crash cannot lose the source and destination.
            let sync_opts = CopyOptions {
                sync: true,
                ..opts.clone()
            };
            let bytes = copy_file(src, &dest, probe, &sync_opts)?;
            // If src is a symlink to a directory, remove only the link.
            if src.symlink_metadata()?.is_dir() {
                fs::remove_dir_all(src)?;
            } else {
                fs::remove_file(src)?;
            }
            Ok(bytes)
        }
        Err(e) => Err(YoinkError::Io(e)),
    }
}
