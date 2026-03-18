use super::progress::byte_progress_bar;
use super::validate_file_op;
use crate::error::CowResult;
use crate::platform;
use crate::{FsProbe, YoinkError};
use indicatif::ProgressBar;
use nix::sys::statvfs::statvfs;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, Write};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// 256KB — reduces syscall overhead for large files
const BUFFER_SIZE: usize = 256 * 1024;

struct DirEntry {
    path: PathBuf,
    rel_path: PathBuf,
    size: u64,
    is_dir: bool,
}

pub fn copy_file(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    parents: bool,
) -> Result<u64, YoinkError> {
    copy_file_with_pb(src, dest, probe, None, parents)
}

fn copy_file_with_pb(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    pb: Option<&ProgressBar>,
    parents: bool,
) -> Result<u64, YoinkError> {
    let (dest, parent) = validate_file_op(src, dest, parents)?;

    // Directory? Route to copy_dir
    if src.is_dir() {
        return copy_dir(src, &dest, probe, parents);
    }

    // Source is readable?
    let mut src_file = match File::open(src) {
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

    let src_meta = src_file.metadata()?;
    let src_size = src_meta.len();

    match probe.cow_attempt(src, &dest) {
        CowResult::Cloned => {
            if let Some(bar) = pb {
                bar.inc(src_size);
            }
            return Ok(src_size);
        }
        _ => {}
    }

    // Enough disk space?
    let available_space = get_available_space(&parent)?;
    if available_space < src_size {
        return Err(YoinkError::NotEnoughSpace {
            required: src_size,
            available: available_space,
        });
    }
    let mut dest_file = match File::create(&dest) {
        Ok(file) => file,
        Err(e) => {
            if e.kind() == io::ErrorKind::PermissionDenied {
                return Err(YoinkError::DestinationReadOnly {
                    destination: dest.clone(),
                });
            }
            return Err(YoinkError::Io(e));
        }
    };

    // COPY OPERATION

    // Create a file-level bar only if no parent bar was passed (single file copy)
    let own_pb = if pb.is_none() {
        let bar = byte_progress_bar(src_size);
        bar.set_message(
            src.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        );
        Some(bar)
    } else {
        None
    };
    let active_pb = pb.or(own_pb.as_ref());

    // clonefile failed — try kernel-space copy (fcopyfile on macOS)
    // If this also fails, fall back to manual buffered loop
    let total_copied = match platform::kernel_copy(&mut src_file, &mut dest_file, &mut |delta| {
        if let Some(bar) = active_pb {
            bar.inc(delta);
        }
    }) {
        Ok(bytes) => bytes,
        Err(_) => {
            // reset file position and truncate partial data for manual fallback
            src_file.seek(io::SeekFrom::Start(0))?;
            dest_file.seek(io::SeekFrom::Start(0))?;
            dest_file.set_len(0)?;
            if let Some(bar) = active_pb {
                bar.set_position(0);
            }

            let mut reader = BufReader::with_capacity(BUFFER_SIZE, src_file);
            let mut writer = BufWriter::with_capacity(BUFFER_SIZE, dest_file);
            let mut buffer = vec![0u8; BUFFER_SIZE];
            let mut copied: u64 = 0;

            loop {
                let bytes_read = reader.read(&mut buffer)?;
                if bytes_read == 0 {
                    break;
                }
                writer.write_all(&buffer[..bytes_read])?;
                copied += bytes_read as u64;
                if let Some(bar) = active_pb {
                    bar.inc(bytes_read as u64);
                }
            }
            writer.flush()?;
            copied
        }
    };

    fs::set_permissions(&dest, src_meta.permissions())?;

    if let Some(bar) = own_pb {
        bar.finish_and_clear();
    }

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

fn copy_dir(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    _parents: bool,
) -> Result<u64, YoinkError> {
    let entries: Vec<DirEntry> = WalkDir::new(src)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| YoinkError::Io(e.into()))?
        .into_iter()
        .map(|e| {
            let rel_path = e.path().strip_prefix(src).unwrap().to_path_buf();
            let is_dir = e.file_type().is_dir();
            let size = if is_dir {
                0
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            };
            DirEntry {
                path: e.into_path(),
                rel_path,
                size,
                is_dir,
            }
        })
        .collect();

    fs::create_dir(dest)?;

    let mut copied: u64 = 0;

    let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

    // copy with progress bar
    let pb = byte_progress_bar(total_bytes);
    pb.set_message(
        src.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
    );

    for entry in &entries {
        let target = dest.join(&entry.rel_path);
        if entry.is_dir {
            fs::create_dir_all(&target)?;
            let dir_meta = fs::metadata(&entry.path)?;
            fs::set_permissions(&target, dir_meta.permissions())?;
        } else {
            copied += copy_file_with_pb(&entry.path, &target, probe, Some(&pb), false)?;
        }
    }

    pb.finish_and_clear();
    Ok(copied)
}
