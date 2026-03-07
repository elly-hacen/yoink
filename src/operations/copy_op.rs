use crate::create_probe;
use crate::error::CowResult;
use crate::{FsProbe, YoinkError};
use nix::sys::statvfs::statvfs;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;
use walkdir::WalkDir;

const BUFFER_SIZE: usize = 64 * 1024; // 64KB

pub fn copy_file(src: &Path, dest: &Path) -> Result<u64, YoinkError> {
    // COMMON VALIDATIONS (run for both files and directories)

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

    // 3. Dest parent exists?
    if !parent.exists() {
        return Err(YoinkError::DestinationNotFound {
            directory: parent.to_path_buf(),
        });
    }

    // 4. Dest does NOT exist?
    if dest.exists() {
        return Err(YoinkError::DestinationExists {
            src: src.to_path_buf(),
            dest: dest.to_path_buf(),
        });
    }

    // Directory? Route to copy_dir (validations above already ran)
    if src.is_dir() {
        return copy_dir(src, dest);
    }

    // FILE-SPECIFIC from here down

    // 5. Source is readable?
    let src_file = match File::open(src) {
        Ok(file) => file,
        Err(e) => {
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(YoinkError::PermissionDenied {
                    path: src.to_path_buf(),
                    operation: "read",
                });
            }
            return Err(YoinkError::Io(e));
        }
    };

    // 6. Get source size
    let src_size = src_file.metadata()?.len();

    let probe = create_probe();
    match probe.cow_attempt(src, dest) {
        CowResult::Cloned => return Ok(src_size),
        _ => {}
    }

    // 8. Dest dir is writable? (create dest file)
    let dest_file = match File::create(dest) {
        Ok(file) => file,
        Err(e) => {
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(YoinkError::DestinationReadOnly {
                    destination: dest.to_path_buf(),
                });
            }
            return Err(YoinkError::Io(e));
        }
    };

    // 9. Enough disk space?
    let available_space = get_available_space(parent)?;
    if available_space < src_size {
        return Err(YoinkError::NotEnoughSpace {
            required: src_size,
            available: available_space,
        });
    }

    // COPY OPERATION

    let mut reader = BufReader::with_capacity(BUFFER_SIZE, src_file);
    let mut writer = BufWriter::with_capacity(BUFFER_SIZE, dest_file);

    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut total_copied: u64 = 0;

    loop {
        let bytes_read = reader.read(&mut buffer)?;
        if bytes_read == 0 {
            break; // EOF
        }

        writer.write_all(&buffer[..bytes_read])?;
        total_copied += bytes_read as u64;
    }

    writer.flush()?;

    Ok(total_copied)
}

fn get_available_space(path: &Path) -> Result<u64, YoinkError> {
    match statvfs(path) {
        Ok(stat) => Ok(stat.blocks_available() as u64 * stat.fragment_size() as u64),
        Err(e) => Err(YoinkError::Io(io::Error::new(
            io::ErrorKind::Other,
            e.to_string(),
        ))),
    }
}

fn copy_dir(src: &Path, dest: &Path) -> Result<u64, YoinkError> {
    fs::create_dir(dest)?;
    let mut total: u64 = 0;

    for entry in WalkDir::new(src) {
        let entry = entry?;
        let rel_path = entry.path().strip_prefix(src).unwrap();
        let target = dest.join(rel_path);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            total += copy_file(entry.path(), &target)?;
        }
    }
    Ok(total)
}
