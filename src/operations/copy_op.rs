use super::progress::{byte_progress_bar, SmoothProgress};
use super::validate_file_op;
use crate::error::CowResult;
use crate::options::{CopyOptions, SymlinkMode};
use crate::platform;
use crate::{FsProbe, YoinkError};
use filetime::{FileTime, set_file_handle_times};
use indicatif::ProgressBar;
use nix::sys::statvfs::statvfs;
use nix::unistd::{Uid, Gid, fchown};
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, symlink as unix_symlink};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// 256 KB buffer keeps syscall overhead low for large files.
const BUFFER_SIZE: usize = 256 * 1024;

// Keep 1 GB free so a copy does not fill the target volume completely.
const DISK_SPACE_SAFETY: u64 = 1024 * 1024 * 1024; // 1GB

struct DirEntry {
    path: PathBuf,
    rel_path: PathBuf,
    is_dir: bool,
    is_symlink: bool,
    permissions: Option<Permissions>,
}

/// Perform a link-mode operation when the flags request one.
/// `known_symlink` avoids an extra stat during directory walks.
fn handle_link_modes(
    src: &Path,
    dest: &Path,
    opts: &CopyOptions,
    known_symlink: Option<bool>,
) -> Option<Result<u64, YoinkError>> {
    // With NoFollow, copy the symlink itself.
    let is_symlink = known_symlink.unwrap_or_else(|| {
        src.symlink_metadata().map(|m| m.is_symlink()).unwrap_or(false)
    });
    if is_symlink && opts.symlink_mode == SymlinkMode::NoFollow {
        let result = fs::read_link(src).and_then(|target| {
            unix_symlink(&target, dest)?;
            Ok(0)
        });
        return Some(result.map_err(YoinkError::Io));
    }

    // -s creates a symlink to the absolute source path.
    if opts.create_symlinks {
        let result = fs::canonicalize(src).and_then(|abs| {
            unix_symlink(&abs, dest)?;
            Ok(0)
        });
        return Some(result.map_err(YoinkError::Io));
    }

    // -l hard-links files. Directories fall through so recursive copies
    // can link their children.
    if opts.create_hardlinks && !src.is_dir() {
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
    if let Some(result) = handle_link_modes(src, &dest, opts, None) {
        return result;
    }

    // Directories use the recursive copy path.
    if src.is_dir() {
        return copy_dir(src, &dest, probe, opts);
    }

    // Refuse special files. Opening a FIFO or device can block or fail.
    // If a followed symlink reaches this point, check the target type.
    let mut src_ft = src.symlink_metadata()?.file_type();
    if src_ft.is_symlink() {
        src_ft = src.metadata()?.file_type();
    }
    if !src_ft.is_file() {
        return Err(YoinkError::NotAFile {
            path: src.to_path_buf(),
        });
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
            // If metadata or sync fails after clonefile succeeds, remove
            // the clone before returning the error.
            let post_clone = (|| -> Result<(), YoinkError> {
                if opts.preserve {
                    preserve_metadata_path(&dest, &src_meta)?;
                }
                if opts.sync {
                    File::open(&dest)?.sync_all()?;
                }
                Ok(())
            })();
            if let Err(e) = post_clone {
                let _ = fs::remove_file(&dest);
                return Err(e);
            }
            if let Some(bar) = pb {
                bar.inc(src_size);
            }
            return Ok(src_size);
        }
    }

    // Keep the 1 GB safety margin from underflowing on nearly full volumes.
    let available_space = get_available_space(&parent)?;
    if available_space.saturating_sub(DISK_SPACE_SAFETY) < src_size {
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

    // Single-file copies own their progress bar; directory copies share one.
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

    // Sparse mode preserves holes instead of writing zero-filled chunks.
    let use_sparse = opts.preserve_sparse && is_sparse(&src_meta);
    let use_kernel = !use_sparse && !opts.skip_xattrs;

    // Directory copies share one cumulative bar. If kernel copy falls back,
    // rewind only this file's portion.
    let bar_start = active_pb.map_or(0, |bar| bar.position());

    // Smooth only the kernel path. Manual and sparse copies already report
    // each chunk.
    let smooth = if use_kernel {
        active_pb.and_then(|bar| SmoothProgress::new(bar, src_size))
    } else {
        None
    };

    let result = (|| -> Result<u64, YoinkError> {
        let total_copied = if use_sparse {
            sparse_copy(&mut src_file, &mut dest_file, active_pb)?
        } else if !use_kernel {
            manual_copy(&mut src_file, &mut dest_file, &mut |delta| {
                if let Some(bar) = active_pb {
                    bar.inc(delta);
                }
            })?
        } else {
            match platform::kernel_copy(&mut src_file, &mut dest_file, &mut |delta| {
                // SmoothProgress consumes real deltas; small files update
                // the bar directly.
                if let Some(ref sp) = smooth {
                    sp.report(delta);
                } else if let Some(bar) = active_pb {
                    bar.inc(delta);
                }
            }) {
                Ok(bytes) => {
                    if let Some(ref sp) = smooth {
                        sp.set_actual(bytes);
                    }
                    bytes
                }
                Err(kernel_err) => {
                    eprintln!("kernel_copy failed ({}), falling back to manual copy", kernel_err);
                    src_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.set_len(0)?;
                    // Rewind this file's progress before retrying with the
                    // manual path.
                    if let Some(ref sp) = smooth {
                        sp.reset();
                    } else if let Some(bar) = active_pb {
                        bar.set_position(bar_start);
                    }
                    manual_copy(&mut src_file, &mut dest_file, &mut |delta| {
                        if let Some(ref sp) = smooth {
                            sp.report(delta);
                        } else if let Some(bar) = active_pb {
                            bar.inc(delta);
                        }
                    })?
                }
            }
        };

        // Cross-device moves delete the source after this copy. sync_all
        // makes the destination durable first.
        if opts.sync {
            dest_file.sync_all()?;
        }

        // Apply permissions through the open handle to avoid a path swap
        // after create_new.
        dest_file.set_permissions(src_meta.permissions())?;

        // -p preserve: timestamps + owner
        if opts.preserve {
            preserve_metadata(&dest_file, &src_meta)?;
        }

        Ok(total_copied)
    })();

    // Stop the interpolation thread before clearing the bar
    if let Some(sp) = smooth {
        sp.finish();
    }

    if let Some(bar) = own_pb {
        bar.finish_and_clear();
    }

    // Clean up partial file on failure
    if result.is_err() {
        let _ = fs::remove_file(&dest);
    }

    result
}

/// Read a chunk and retry if a signal interrupts the syscall.
fn read_chunk(src_file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match src_file.read(buffer) {
            Ok(n) => return Ok(n),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
}

fn manual_copy(
    src_file: &mut File,
    dest_file: &mut File,
    report: &mut dyn FnMut(u64),
) -> Result<u64, YoinkError> {
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut copied: u64 = 0;

    loop {
        let bytes_read = read_chunk(src_file, &mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        dest_file.write_all(&buffer[..bytes_read])?;
        copied += bytes_read as u64;
        report(bytes_read as u64);
    }
    dest_file.flush()?;
    Ok(copied)
}

fn sparse_copy(
    src_file: &mut File,
    dest_file: &mut File,
    pb: Option<&ProgressBar>,
) -> Result<u64, YoinkError> {
    // Sparse copy skips all-zero chunks and creates holes with seek.
    let mut buffer = vec![0u8; BUFFER_SIZE];
    let mut copied: u64 = 0;
    let mut offset: u64 = 0;

    loop {
        let bytes_read = read_chunk(src_file, &mut buffer)?;
        if bytes_read == 0 {
            break;
        }

        let chunk = &buffer[..bytes_read];
        if chunk.iter().all(|&b| b == 0) {
            // Seek over zero-filled chunks to leave a hole.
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
    // Preserve a trailing hole. Use bytes actually read in case the source
    // size changed during copy.
    dest_file.set_len(offset)?;
    dest_file.flush()?;
    Ok(copied)
}

fn is_sparse(meta: &fs::Metadata) -> bool {
    // POSIX st_blocks uses 512-byte units regardless of filesystem block size.
    let block_bytes = meta.blocks().saturating_mul(512);
    block_bytes < meta.len()
}

/// Apply timestamps and ownership through the open destination handle.
/// Path-based chown would follow a symlink if the path was swapped after creation.
fn preserve_metadata(dest_file: &File, meta: &fs::Metadata) -> Result<(), YoinkError> {
    // Timestamps
    let atime = FileTime::from_last_access_time(meta);
    let mtime = FileTime::from_last_modification_time(meta);
    set_file_handle_times(dest_file, Some(atime), Some(mtime))?;

    // Preserve owner when permissions allow it.
    let uid = Uid::from_raw(meta.uid());
    let gid = Gid::from_raw(meta.gid());
    let _ = fchown(dest_file, Some(uid), Some(gid));

    Ok(())
}

/// Variant for CoW clones and directories where only a path is available.
fn preserve_metadata_path(dest: &Path, meta: &fs::Metadata) -> Result<(), YoinkError> {
    preserve_metadata(&File::open(dest)?, meta)
}

fn get_available_space(path: &Path) -> Result<u64, YoinkError> {
    match statvfs(path) {
        // Saturate instead of wrapping on very large volumes.
        Ok(stat) => Ok((stat.blocks_available() as u64)
            .saturating_mul(stat.fragment_size() as u64)),
        Err(e) => Err(YoinkError::Io(io::Error::other(e.to_string()))),
    }
}

fn copy_dir(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    // Source device for -x.
    let src_dev = if opts.no_cross_mount {
        Some(fs::metadata(src)?.dev())
    } else {
        None
    };

    let follow_links = opts.symlink_mode == SymlinkMode::FollowAll;

    let mut total_bytes: u64 = 0;
    let entries: Vec<DirEntry> = WalkDir::new(src)
        .follow_links(follow_links)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter(|e| {
            // With -x, skip entries we cannot prove are on the source device.
            if let Some(dev) = src_dev {
                let same_dev = e.metadata().map(|m| m.dev() == dev).unwrap_or(false);
                if !same_dev {
                    return false;
                }
            }
            // Skip special files inside directories. With follow_links,
            // file_type is the target type.
            let ft = e.file_type();
            if !ft.is_dir() && !ft.is_file() && !(e.path_is_symlink() && !follow_links) {
                return false;
            }
            true
        })
        .map(|e| {
            let rel_path = e.path().strip_prefix(src).unwrap_or(e.path()).to_path_buf();
            let is_dir = e.file_type().is_dir();
            // With follow_links, walkdir reports target metadata. Only keep
            // symlink entries when copying links.
            let is_symlink = e.path_is_symlink() && !follow_links && e.depth() > 0;
            // Store metadata before into_path consumes the entry.
            let permissions = if is_dir {
                e.metadata().ok().map(|m| m.permissions())
            } else if is_symlink {
                None
            } else {
                let meta = e.metadata().ok();
                total_bytes += meta.as_ref().map(|m| m.len()).unwrap_or(0);
                meta.map(|m| m.permissions())
            };
            DirEntry {
                path: e.into_path(),
                rel_path,
                is_dir,
                is_symlink,
                permissions,
            }
        })
        .collect();

    fs::create_dir(dest)?;

    let pb = byte_progress_bar(total_bytes);
    pb.set_message(
        src.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string(),
    );

    let child_opts = CopyOptions {
        verbose: false, // Directory copy handles verbose output.
        // -H follows only command-line symlinks; nested links are copied as links.
        symlink_mode: if opts.symlink_mode == SymlinkMode::FollowCmdLine {
            SymlinkMode::NoFollow
        } else {
            opts.symlink_mode
        },
        ..opts.clone()
    };

    // Keep progress bar cleanup outside the copy result.
    let result = (|| -> Result<u64, YoinkError> {
        let mut copied: u64 = 0;

        // Apply directory metadata after children are copied. Setting
        // read-only perms early can block child creation, and child writes
        // update parent mtimes.
        let mut pending_dirs: Vec<&DirEntry> = Vec::new();

        for entry in &entries {
            let target = dest.join(&entry.rel_path);

            if opts.verbose && !entry.rel_path.as_os_str().is_empty() {
                eprintln!("{} -> {}", entry.path.display(), target.display());
            }

            if let Some(result) =
                handle_link_modes(&entry.path, &target, &child_opts, Some(entry.is_symlink))
            {
                result?;
            } else if entry.is_dir {
                fs::create_dir_all(&target)?;
                pending_dirs.push(entry);
            } else {
                copied += copy_file_with_pb(&entry.path, &target, probe, Some(&pb), &child_opts)?;
            }
        }

        // Apply child directory metadata before parent metadata.
        for entry in pending_dirs.iter().rev() {
            let target = dest.join(&entry.rel_path);
            // Permissions were captured during the walk.
            if let Some(perms) = &entry.permissions {
                fs::set_permissions(&target, perms.clone())?;
            }
            if opts.preserve {
                let dir_meta = fs::metadata(&entry.path)?;
                preserve_metadata_path(&target, &dir_meta)?;
            }
        }

        Ok(copied)
    })();

    pb.finish_and_clear();
    result
}
