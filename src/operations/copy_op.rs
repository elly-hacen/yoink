//! The copy engines: whole-tree and per-file CoW clones, kernel-assisted
//! copies, manual and sparse fallbacks, and recursive directory copies.

use super::progress::{SmoothProgress, byte_progress_bar};
use super::{OverwritePlan, plan_file_op, remove_dest};
use crate::error::CowResult;
use crate::options::{CopyOptions, SymlinkMode};
use crate::platform;
use crate::util::parent_or_cwd;
use crate::{FsProbe, YoinkError};
use filetime::{FileTime, set_file_handle_times};
use indicatif::ProgressBar;
use nix::sys::statvfs::statvfs;
use nix::unistd::{Gid, Uid, fchown};
use std::fs::{self, File, Permissions};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::{MetadataExt, symlink as unix_symlink};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

// 256 KB buffer keeps syscall overhead low for large files.
const BUFFER_SIZE: usize = 256 * 1024;

// Keep 1 GB free so a copy does not fill the target volume completely.
const DISK_SPACE_SAFETY: u64 = 1024 * 1024 * 1024; // 1GB

/// Result of a copy operation.
pub struct CopyOutcome {
    /// Bytes copied. `None` when the whole tree was CoW-cloned in one
    /// syscall and the size was deliberately not computed.
    pub bytes: Option<u64>,
    /// Entries not copied: special files, or entries filtered by `-x`.
    /// A move must not delete its source while this is non-zero.
    pub skipped: usize,
}

struct WalkedEntry {
    path: PathBuf,
    is_dir: bool,
    is_symlink: bool,
    is_fifo: bool,
    permissions: Option<Permissions>,
}

/// Copy `src` — a file, directory tree, or symlink — to `dest`.
///
/// Picks the fastest engine available: CoW clone, kernel copy, then a
/// manual buffered copy. Directory sources are copied recursively.
///
/// # Errors
///
/// Planning failures (missing source, refused overwrite, self-copy),
/// permission and I/O errors, and [`YoinkError::NotEnoughSpace`] when the
/// destination volume lacks room.
pub fn copy_path(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<CopyOutcome, YoinkError> {
    let (dest, plan) = plan_file_op(src, dest, opts)?;
    copy_with_plan(src, &dest, plan, probe, opts)
}

/// Copy with an already-validated destination. Move's cross-device fallback
/// enters here so validation (and any `-i` prompt) runs exactly once.
pub(crate) fn copy_with_plan(
    src: &Path,
    dest: &Path,
    plan: OverwritePlan,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<CopyOutcome, YoinkError> {
    if opts.verbose {
        eprintln!("{} -> {}", src.display(), dest.display());
    }

    if let Some(result) = link_instead_of_copy(src, dest, opts, None, None, plan) {
        return result.map(|bytes| CopyOutcome {
            bytes: Some(bytes),
            skipped: 0,
        });
    }

    if src.is_dir() {
        return copy_dir(src, dest, plan, probe, opts);
    }

    copy_regular_file(src, dest, plan, probe, None, true, opts).map(|bytes| CopyOutcome {
        bytes: Some(bytes),
        skipped: 0,
    })
}

/// Perform a link-mode operation when the flags request one.
/// `known_symlink`/`known_dir` avoid extra stats during directory walks.
/// An existing destination (plan RemoveFirst) is removed only after the
/// link source has been read, so a failure cannot cost the old destination.
fn link_instead_of_copy(
    src: &Path,
    dest: &Path,
    opts: &CopyOptions,
    known_symlink: Option<bool>,
    known_dir: Option<bool>,
    plan: OverwritePlan,
) -> Option<Result<u64, YoinkError>> {
    // With NoFollow, copy the symlink itself.
    let is_symlink = known_symlink.unwrap_or_else(|| {
        src.symlink_metadata()
            .map(|m| m.is_symlink())
            .unwrap_or(false)
    });
    if is_symlink && opts.symlink_mode == SymlinkMode::NoFollow {
        let result = (|| -> Result<u64, YoinkError> {
            let target = fs::read_link(src)?;
            if plan == OverwritePlan::RemoveFirst {
                remove_dest(dest)?;
            }
            unix_symlink(&target, dest)?;
            Ok(0)
        })();
        return Some(result);
    }

    // -s creates a symlink to the absolute source path.
    if opts.create_symlinks {
        let result = (|| -> Result<u64, YoinkError> {
            let abs = fs::canonicalize(src)?;
            if plan == OverwritePlan::RemoveFirst {
                remove_dest(dest)?;
            }
            unix_symlink(&abs, dest)?;
            Ok(0)
        })();
        return Some(result);
    }

    // -l hard-links files. Directories fall through so recursive copies
    // can link their children.
    let is_dir = known_dir.unwrap_or_else(|| src.is_dir());
    if opts.create_hardlinks && !is_dir {
        let result = (|| -> Result<u64, YoinkError> {
            if plan == OverwritePlan::RemoveFirst {
                remove_dest(dest)?;
            }
            fs::hard_link(src, dest)?;
            Ok(0)
        })();
        return Some(result);
    }

    None
}

/// Copy one regular file.
///
/// `pb` is Some only when called from copy_dir, which already walked the
/// tree, checked disk space once, and guarantees a fresh dest path; child
/// copies therefore skip validation and the space check (`check_space`).
fn copy_regular_file(
    src: &Path,
    dest: &Path,
    plan: OverwritePlan,
    probe: &dyn FsProbe,
    pb: Option<&ProgressBar>,
    check_space: bool,
    opts: &CopyOptions,
) -> Result<u64, YoinkError> {
    // O_NONBLOCK so a FIFO cannot block the open; a regular file's reads are
    // unaffected by it.
    let mut open_opts = File::options();
    open_opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.custom_flags(nix::libc::O_NONBLOCK);
    }
    let mut src_file = match open_opts.open(src) {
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

    // fstat the open handle: unlike a path stat before the open, this cannot
    // race with a path swap. Refuse special files here.
    let src_meta = src_file.metadata()?;
    if !src_meta.is_file() {
        return Err(YoinkError::NotAFile {
            path: src.to_path_buf(),
        });
    }
    let src_size = src_meta.len();

    // The source is open and verified; only now is it safe to clear an
    // existing destination.
    if plan == OverwritePlan::RemoveFirst {
        remove_dest(dest)?;
    }

    // CoW clone (skip when -X because clonefile copies xattrs too)
    if !opts.skip_xattrs
        && let CowResult::Cloned = probe.try_cow_clone(src, dest)
    {
        // If metadata or sync fails after clonefile succeeds, remove
        // the clone before returning the error.
        let post_clone = (|| -> Result<(), YoinkError> {
            if opts.preserve || opts.sync {
                let dest_file = File::open(dest)?;
                if opts.preserve {
                    preserve_owner(&dest_file, &src_meta);
                    preserve_times(&dest_file, &src_meta)?;
                }
                if opts.sync {
                    dest_file.sync_all()?;
                }
            }
            Ok(())
        })();
        if let Err(e) = post_clone {
            let _ = fs::remove_file(dest);
            return Err(e);
        }
        if let Some(bar) = pb {
            bar.inc(src_size);
        }
        return Ok(src_size);
    }

    // Directory copies check space once for the whole tree instead.
    if check_space {
        // Keep the 1 GB safety margin from underflowing on nearly full volumes.
        let available_space = available_space(parent_or_cwd(dest))?;
        if available_space.saturating_sub(DISK_SPACE_SAFETY) < src_size {
            return Err(YoinkError::NotEnoughSpace {
                required: src_size,
                available: available_space,
            });
        }
    }

    let mut dest_file = match File::create_new(dest) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(YoinkError::DestinationExists {
                src: src.to_path_buf(),
                dest: dest.to_path_buf(),
            });
        }
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            return Err(YoinkError::DestinationReadOnly {
                destination: dest.to_path_buf(),
            });
        }
        Err(e) => return Err(YoinkError::Io(e)),
    };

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
            match platform::kernel_copy(&src_file, &dest_file, opts.preserve, &mut |delta| {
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
                Err(e) if is_kernel_copy_unsupported(&e) => {
                    let notice = || eprintln!("kernel copy unavailable ({}), using manual copy", e);
                    match active_pb {
                        Some(bar) => bar.suspend(notice),
                        None => notice(),
                    }
                    src_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.seek(io::SeekFrom::Start(0))?;
                    dest_file.set_len(0)?;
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
                // Real I/O errors (ENOSPC, EIO) propagate: the manual engine
                // would only re-read the whole file to fail the same way.
                Err(e) => return Err(YoinkError::Io(e)),
            }
        };

        // Cross-device moves delete the source after this copy. sync_all
        // makes the destination durable first.
        if opts.sync {
            dest_file.sync_all()?;
        }

        // chown before chmod: chown clears setuid/setgid, so the reverse
        // order would strip those bits from a -P copy. Times go last.
        if opts.preserve {
            preserve_owner(&dest_file, &src_meta);
        }
        dest_file.set_permissions(src_meta.permissions())?;
        if opts.preserve {
            preserve_times(&dest_file, &src_meta)?;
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
        let _ = fs::remove_file(dest);
    }

    result
}

/// Errors that mean the kernel mechanism is unavailable and the manual
/// engine is worth trying.
fn is_kernel_copy_unsupported(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::Unsupported
        || matches!(
            e.raw_os_error(),
            Some(v) if v == nix::libc::ENOTSUP || v == nix::libc::EINVAL
        )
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
    Ok(copied)
}

fn is_sparse(meta: &fs::Metadata) -> bool {
    // POSIX st_blocks uses 512-byte units regardless of filesystem block size.
    let block_bytes = meta.blocks().saturating_mul(512);
    block_bytes < meta.len()
}

/// chown through the open destination handle. A path-based chown could
/// follow a symlink if the path was swapped after creation. Failure is a
/// warning, not an error, matching cp -p: most non-root copies cannot
/// preserve foreign ownership.
fn preserve_owner(dest_file: &File, meta: &fs::Metadata) {
    let uid = Uid::from_raw(meta.uid());
    let gid = Gid::from_raw(meta.gid());
    if let Err(e) = fchown(dest_file, Some(uid), Some(gid)) {
        eprintln!("yoink: warning: cannot preserve ownership: {}", e);
    }
}

fn preserve_times(dest_file: &File, meta: &fs::Metadata) -> Result<(), YoinkError> {
    let atime = FileTime::from_last_access_time(meta);
    let mtime = FileTime::from_last_modification_time(meta);
    set_file_handle_times(dest_file, Some(atime), Some(mtime))?;
    Ok(())
}

fn available_space(path: &Path) -> Result<u64, YoinkError> {
    match statvfs(path) {
        // Saturate instead of wrapping on very large volumes.
        Ok(stat) => Ok((stat.blocks_available() as u64).saturating_mul(stat.fragment_size())),
        Err(e) => Err(YoinkError::Io(io::Error::from_raw_os_error(e as i32))),
    }
}

fn copy_dir(
    src: &Path,
    dest: &Path,
    plan: OverwritePlan,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<CopyOutcome, YoinkError> {
    // Replacing an existing directory: copy to a temp sibling first, then
    // swap. Removing the old tree up front would lose it whenever any file
    // later fails to read (an unreadable child, disk full, ...).
    if plan == OverwritePlan::RemoveFirst {
        return replace_dir(src, dest, probe, opts);
    }

    // Whole-tree CoW clone: one syscall replaces the walk and every
    // per-file copy. Only when a faithful clone is exactly what was asked
    // for: no per-entry filtering (-x), no link rewriting (-s/-l/-L), no
    // per-file listing (-v), and no ownership preservation (-P), which a
    // clone does not do.
    let clone_eligible = !opts.skip_xattrs
        && !opts.verbose
        && !opts.preserve
        && !opts.sync
        && !opts.create_symlinks
        && !opts.create_hardlinks
        && !opts.no_cross_mount
        && opts.symlink_mode != SymlinkMode::FollowAll;
    if clone_eligible && let CowResult::Cloned = probe.try_cow_clone(src, dest) {
        return Ok(CopyOutcome {
            bytes: None,
            skipped: 0,
        });
    }

    // Source device for -x.
    let src_dev = if opts.no_cross_mount {
        Some(fs::metadata(src)?.dev())
    } else {
        None
    };

    let follow_links = opts.symlink_mode == SymlinkMode::FollowAll;

    let mut entries: Vec<WalkedEntry> = Vec::new();
    let mut total_bytes: u64 = 0;
    let mut skipped: usize = 0;

    for entry in WalkDir::new(src).follow_links(follow_links) {
        let e = entry?;
        let ft = e.file_type();
        // With follow_links, walkdir reports target metadata. Only keep
        // symlink entries when copying links.
        let is_symlink = e.path_is_symlink() && !follow_links && e.depth() > 0;
        let is_dir = ft.is_dir();
        // One stat per entry, shared by the -x check, sizing, and perms.
        let meta = e.metadata().ok();

        // With -x, skip entries we cannot prove are on the source device.
        if let Some(dev) = src_dev
            && !meta.as_ref().map(|m| m.dev() == dev).unwrap_or(false)
        {
            eprintln!(
                "yoink: skipping '{}': different filesystem (-x)",
                e.path().display()
            );
            skipped += 1;
            continue;
        }

        // FIFOs are recreated like cp -R does. Other special files
        // (devices, sockets) are not copied; the count matters because a
        // move must not delete a source that still holds them.
        let is_fifo = {
            use std::os::unix::fs::FileTypeExt;
            !is_symlink && ft.is_fifo()
        };
        if !is_dir && !is_symlink && !is_fifo && !ft.is_file() {
            eprintln!(
                "yoink: skipping '{}': not a regular file",
                e.path().display()
            );
            skipped += 1;
            continue;
        }

        let permissions = if is_symlink {
            None
        } else {
            if ft.is_file() {
                total_bytes += meta.as_ref().map(|m| m.len()).unwrap_or(0);
            }
            meta.map(|m| m.permissions())
        };
        entries.push(WalkedEntry {
            path: e.into_path(),
            is_dir,
            is_symlink,
            is_fifo,
            permissions,
        });
    }

    // Same-device copies typically CoW-clone per file and need no free
    // space; check once for the whole tree, and only when leaving the
    // source device.
    if let Ok(dest_info) = probe.fs_info(parent_or_cwd(dest))
        && fs::metadata(src)?.dev() != dest_info.dev_id
    {
        let available = available_space(parent_or_cwd(dest))?;
        if available.saturating_sub(DISK_SPACE_SAFETY) < total_bytes {
            return Err(YoinkError::NotEnoughSpace {
                required: total_bytes,
                available,
            });
        }
    }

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
        let mut pending_dirs: Vec<&WalkedEntry> = Vec::new();

        for entry in &entries {
            let rel = entry.path.strip_prefix(src).unwrap_or(&entry.path);
            let target = dest.join(rel);

            if opts.verbose && !rel.as_os_str().is_empty() {
                // suspend keeps the listing from garbling the bar.
                pb.suspend(|| eprintln!("{} -> {}", entry.path.display(), target.display()));
            }

            if entry.is_dir {
                // Always a real directory, even with -s/-l: linking a
                // directory would route the children created next straight
                // back into the source tree.
                fs::create_dir_all(&target)?;
                pending_dirs.push(entry);
            } else if entry.is_fifo {
                recreate_fifo(&target, entry.permissions.as_ref())?;
            } else if let Some(result) = link_instead_of_copy(
                &entry.path,
                &target,
                &child_opts,
                Some(entry.is_symlink),
                Some(false),
                OverwritePlan::Fresh,
            ) {
                result?;
            } else {
                // Children skip validation and the space check: the tree
                // was validated once and the dest tree is fresh.
                copied += copy_regular_file(
                    &entry.path,
                    &target,
                    OverwritePlan::Fresh,
                    probe,
                    Some(&pb),
                    false,
                    &child_opts,
                )?;
            }
        }

        // Apply child directory metadata before parent metadata.
        for entry in pending_dirs.iter().rev() {
            let rel = entry.path.strip_prefix(src).unwrap_or(&entry.path);
            let target = dest.join(rel);
            if opts.preserve {
                let dir_meta = fs::metadata(&entry.path)?;
                let dir_file = File::open(&target)?;
                // Same order as files: chown before chmod (chown clears
                // setgid), times last.
                preserve_owner(&dir_file, &dir_meta);
                if let Some(perms) = &entry.permissions {
                    dir_file.set_permissions(perms.clone())?;
                }
                preserve_times(&dir_file, &dir_meta)?;
            } else if let Some(perms) = &entry.permissions {
                fs::set_permissions(&target, perms.clone())?;
            }
        }

        Ok(copied)
    })();

    pb.finish_and_clear();
    result.map(|bytes| CopyOutcome {
        bytes: Some(bytes),
        skipped,
    })
}

/// Replace an existing directory dest without a window where the old data
/// is gone but the new copy is unproven: copy src to a temp sibling, move
/// the old dest aside, swap the new tree in, then drop the old one. Any
/// failure restores the original dest.
fn replace_dir(
    src: &Path,
    dest: &Path,
    probe: &dyn FsProbe,
    opts: &CopyOptions,
) -> Result<CopyOutcome, YoinkError> {
    let tmp = tmp_sibling(dest, "new");
    // A stale temp from a crashed run would make create_dir fail.
    let _ = fs::remove_dir_all(&tmp);
    let outcome = match copy_dir(src, &tmp, OverwritePlan::Fresh, probe, opts) {
        Ok(outcome) => outcome,
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
    };

    let aside = tmp_sibling(dest, "old");
    if let Err(e) = fs::rename(dest, &aside) {
        let _ = fs::remove_dir_all(&tmp);
        return Err(e.into());
    }
    match fs::rename(&tmp, dest) {
        Ok(()) => {
            // remove_dest, not remove_dir_all: the old dest may be a symlink.
            let _ = remove_dest(&aside);
            Ok(outcome)
        }
        Err(e) => {
            // Put the old tree back; the failed copy is discarded.
            let _ = fs::rename(&aside, dest);
            let _ = fs::remove_dir_all(&tmp);
            Err(e.into())
        }
    }
}

/// Unique sibling path in dest's parent so renames stay on one device.
fn tmp_sibling(dest: &Path, tag: &str) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".yoink-{}-{}", tag, std::process::id()));
    dest.with_file_name(name)
}

/// Recreate a FIFO at target with the source's permission bits.
fn recreate_fifo(target: &Path, perms: Option<&Permissions>) -> Result<(), YoinkError> {
    use nix::sys::stat::Mode;
    use std::os::unix::fs::PermissionsExt;
    let bits = perms.map(|p| p.mode() & 0o7777).unwrap_or(0o644);
    let mode = Mode::from_bits_truncate(bits as nix::libc::mode_t);
    nix::unistd::mkfifo(target, mode)
        .map_err(|e| YoinkError::Io(io::Error::from_raw_os_error(e as i32)))
}
