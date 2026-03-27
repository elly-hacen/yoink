use super::progress::byte_progress_bar;
use super::validate_file_op;
use crate::error::CowResult;
use crate::options::{CopyOptions, SymlinkMode};
use crate::platform;
use crate::{FsProbe, YoinkError};
use filetime::{FileTime, set_file_times};
use indicatif::ProgressBar;
use nix::sys::statvfs::statvfs;
use nix::unistd::{Uid, Gid, chown};
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, symlink as unix_symlink};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// 256KB -- reduces syscall overhead for large files
const BUFFER_SIZE: usize = 256 * 1024;

struct DirEntry {
    path: PathBuf,
    rel_path: PathBuf,
    size: u64,
    is_dir: bool,
    is_symlink: bool,
    permissions: Option<Permissions>,
}

/// If src should be linked instead of copied, do it and return the result. Otherwise None.
fn handle_link_modes(
    src: &Path,
    dest: &Path,
    opts: &CopyOptions,
) -> Option<Result<u64, YoinkError>> {
    // Symlink on source with NoFollow: copy symlink as symlink
    if let Ok(meta) = src.symlink_metadata() {
        if meta.is_symlink() && opts.symlink_mode == SymlinkMode::NoFollow {
            let result = fs::read_link(src).and_then(|target| {
                unix_symlink(&target, dest)?;
                Ok(0)
            });
            return Some(result.map_err(YoinkError::Io));
        }
    }

    // -s: create symbolic link instead of copying
    if opts.create_symlinks {
        let result = fs::canonicalize(src).and_then(|abs| {
            unix_symlink(&abs, dest)?;
            Ok(0)
        });
        return Some(result.map_err(YoinkError::Io));
    }

    // -l: create hard link instead of copying
    if opts.create_hardlinks {
        let result = fs::hard_link(src, dest).map(|_| 0);
        return Some(result.map_err(YoinkError::Io));
    }

    None
}

pub fn copy_file(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    copy_file_with_pb(src, dest, probe, None, opts)
}

fn copy_file_with_pb(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    pb: Option<&ProgressBar>,
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    let (dest, parent) = validate_file_op(src, dest, opts)?;

    // -v verbose: print source -> dest
    if opts.verbose {
        eprintln!("{} -> {}", src.display(), dest.display());
    }

    // Symlink/hardlink modes
    if let Some(result) = handle_link_modes(src, &dest, opts) {
        return result;
    }

    // Directory? Route to copy_dir
    if src.is_dir() {
        return copy_dir(src, &dest, probe, opts);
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

    // CoW clone (skip when -X because clonefile copies xattrs too)
    if !opts.skip_xattrs {
        if let CowResult::Cloned = probe.cow_attempt(src, &dest) {
            if opts.preserve {
                preserve_metadata(&dest, &src_meta)?;
            }
            if let Some(bar) = pb {
                bar.inc(src_size);
            }
            return Ok(src_size);
        }
    }

    // Enough disk space?
    let available_space = get_available_space(&parent)?;
    if available_space < src_size {
        return Err(YoinkError::NotEnoughSpace {
            required: src_size,
            available: available_space,
        });
    }

    let mut dest_file = match File::create_new(&dest) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(YoinkError::DestinationExists {
                src: src.to_path_buf(),
                dest: dest.clone(),
            });
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            return Err(YoinkError::DestinationReadOnly {
                destination: dest.clone(),
            });
        }
        Err(e) => return Err(YoinkError::Io(e)),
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

    // -S sparse: detect and preserve holes
    let use_sparse = opts.preserve_sparse && is_sparse(&src_meta);

    let result = (|| -> Result<u64, YoinkError> {
        let total_copied = if use_sparse {
            sparse_copy(&mut src_file, &mut dest_file, src_size, active_pb)?
        } else if opts.skip_xattrs {
            // Skip xattrs: can't use kernel_copy with COPYFILE_ALL, go manual
            manual_copy(&mut src_file, &mut dest_file, active_pb)?
        } else {
            match platform::kernel_copy(&mut src_file, &mut dest_file, &mut |delta| {
                if let Some(bar) = active_pb {
                    bar.inc(delta);
                }
            }) {
                Ok(bytes) => bytes,
                Err(kernel_err) => {
                    eprintln!("kernel_copy failed ({}), falling back to manual copy", kernel_err);
                    src_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.set_len(0)?;
                    if let Some(bar) = active_pb {
                        bar.set_position(0);
                    }
                    manual_copy(&mut src_file, &mut dest_file, active_pb)?
                }
            }
        };

        // Always copy permissions
        fs::set_permissions(&dest, src_meta.permissions())?;

        // -p preserve: timestamps + owner
        if opts.preserve {
            preserve_metadata(&dest, &src_meta)?;
        }

        Ok(total_copied)
    })();

    if let Some(bar) = own_pb {
        bar.finish_and_clear();
    }

    // Clean up partial file on failure
    if result.is_err() {
        let _ = fs::remove_file(&dest);
    }

    result
}

fn manual_copy(
    src_file: &mut File,
    dest_file: &mut File,
    pb: Option<&ProgressBar>,
) -> Result<u64, YoinkError> {
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut copied: u64 = 0;

    loop {
        let bytes_read = src_file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        dest_file.write_all(&buffer[..bytes_read])?;
        copied += bytes_read as u64;
        if let Some(bar) = pb {
            bar.inc(bytes_read as u64);
        }
    }
    dest_file.flush()?;
    Ok(copied)
}

fn sparse_copy(
    src_file: &mut File,
    dest_file: &mut File,
    src_size: u64,
    pb: Option<&ProgressBar>,
) -> Result<u64, YoinkError> {
    // Basic sparse copy: read blocks, skip all-zero blocks (leave holes)
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut copied: u64 = 0;
    let mut offset: u64 = 0;

    loop {
        let bytes_read = src_file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }

        let chunk = &buffer[..bytes_read];
        if chunk.iter().all(|&b| b == 0) {
            // All zeros: seek past this block to create a hole
            offset += bytes_read as u64;
            dest_file.seek(io::SeekFrom::Start(offset))?;
        } else {
            dest_file.write_all(chunk)?;
            offset += bytes_read as u64;
        }
        copied += bytes_read as u64;
        if let Some(bar) = pb {
            bar.inc(bytes_read as u64);
        }
    }
    // Trailing hole: the loop won't write past it, so set final size explicitly
    dest_file.set_len(src_size)?;
    dest_file.flush()?;
    Ok(copied)
}

fn is_sparse(meta: &fs::Metadata) -> bool {
    // st_blocks is always in 512-byte units per POSIX, regardless of filesystem block size
    let block_bytes = meta.blocks() * 512;
    block_bytes < meta.len()
}

fn preserve_metadata(dest: &Path, meta: &fs::Metadata) -> Result<(), YoinkError> {
    // Timestamps
    let atime = FileTime::from_last_access_time(meta);
    let mtime = FileTime::from_last_modification_time(meta);
    set_file_times(dest, atime, mtime)?;

    // Owner (uid/gid) -- may fail without root, that's OK
    let uid = Uid::from_raw(meta.uid());
    let gid = Gid::from_raw(meta.gid());
    let _ = chown(dest, Some(uid), Some(gid));

    Ok(())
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
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    // Get source device id for -x (no cross mount)
    let src_dev = if opts.no_cross_mount {
        Some(fs::metadata(src)?.dev())
    } else {
        None
    };

    let follow_links = opts.symlink_mode == SymlinkMode::FollowAll;

    let entries: Vec<DirEntry> = WalkDir::new(src)
        .follow_links(follow_links)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| YoinkError::Io(e.into()))?
        .into_iter()
        .filter(|e| {
            // -x: skip entries on different devices
            if let Some(dev) = src_dev {
                if let Ok(m) = e.metadata() {
                    if m.dev() != dev {
                        return false;
                    }
                }
            }
            true
        })
        .map(|e| {
            let rel_path = e.path().strip_prefix(src).unwrap_or(e.path()).to_path_buf();
            let is_dir = e.file_type().is_dir();
            let is_symlink = e.path_is_symlink();
            // Grab metadata now — into_path() below consumes the entry
            let (size, permissions) = if is_dir {
                let perms = e.metadata().ok().map(|m| m.permissions());
                (0, perms)
            } else if is_symlink {
                (0, None)
            } else {
                let meta = e.metadata().ok();
                let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let perms = meta.map(|m| m.permissions());
                (size, perms)
            };
            DirEntry {
                path: e.into_path(),
                rel_path,
                size,
                is_dir,
                is_symlink,
                permissions,
            }
        })
        .collect();

    fs::create_dir(dest)?;

    let mut copied: u64 = 0;

    let total_bytes: u64 = entries.iter().map(|e| e.size).sum();

    let pb = byte_progress_bar(total_bytes);
    pb.set_message(
        src.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
    );

    // Already printing verbose at dir level, don't double-print per file
    let child_opts = CopyOptions {
        verbose: false, // verbose already printed at dir level
        ..opts.clone()
    };

    for entry in &entries {
        let target = dest.join(&entry.rel_path);

        if opts.verbose && !entry.rel_path.as_os_str().is_empty() {
            eprintln!("{} -> {}", entry.path.display(), target.display());
        }

        // Symlink: copy the link itself, not what it points to
        if entry.is_symlink && opts.symlink_mode == SymlinkMode::NoFollow {
            let link_target = fs::read_link(&entry.path)?;
            unix_symlink(&link_target, &target)?;
        } else if entry.is_dir {
            fs::create_dir_all(&target)?;
            // Already have permissions from the scan, no extra stat needed
            if let Some(perms) = &entry.permissions {
                fs::set_permissions(&target, perms.clone())?;
            }
            if opts.preserve {
                let dir_meta = fs::metadata(&entry.path)?;
                preserve_metadata(&target, &dir_meta)?;
            }
        } else if let Some(result) = handle_link_modes(&entry.path, &target, &child_opts) {
            result?;
        } else {
            copied += copy_file_with_pb(&entry.path, &target, probe, Some(&pb), &child_opts)?;
        }
    }

    if opts.preserve {
        let dir_meta = fs::metadata(src)?;
        preserve_metadata(dest, &dir_meta)?;
    }

    pb.finish_and_clear();
    Ok(copied)
}
