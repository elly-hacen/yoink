//! macOS implementation: `clonefile` CoW clones with per-device negative
//! caching, and `fcopyfile` kernel copies with progress callbacks.

use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, NotAttemptedReason, YoinkError};
use crate::util::parent_or_cwd;
use nix::libc::{ENOTSUP, EPERM};
use nix::libc::{c_char, c_int};
use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::fs::metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::{fs::File, io, os::unix::io::AsRawFd};

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    unsafe fn clonefile(src: *const c_char, dest: *const c_char, flags: c_int) -> c_int;

    unsafe fn copyfile_state_alloc() -> *mut c_void;
    unsafe fn copyfile_state_free(state: *mut c_void) -> c_int;
    unsafe fn copyfile_state_set(state: *mut c_void, flag: u32, value: *const c_void) -> c_int;
    unsafe fn copyfile_state_get(state: *mut c_void, flag: u32, dst: *mut c_void) -> c_int;
    unsafe fn fcopyfile(from: c_int, to: c_int, state: *mut c_void, flags: u32) -> c_int;
}

/// [`FsProbe`] backed by `clonefile`, with per-device negative caching so a
/// filesystem that refused once is not retried for every file.
pub struct MacOsProbe {
    /// Negative-only cache: maps `dev_id` to the `CowError` that device hit.
    cow_cache: RwLock<HashMap<u64, CowError>>,
    fs_cache: RwLock<HashMap<PathBuf, FsInfo>>,
}

impl Default for MacOsProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl MacOsProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RwLock::new(HashMap::new()),
            fs_cache: RwLock::new(HashMap::new()),
        }
    }

    /// Call macOS clonefile() syscall. Returns Ok(()) on success, CowError on failure.
    fn try_clonefile(&self, src: &Path, dest: &Path) -> Result<(), CowError> {
        let c_src = CString::new(src.as_os_str().as_bytes()).map_err(|_| CowError::InvalidPath)?;
        let c_dest =
            CString::new(dest.as_os_str().as_bytes()).map_err(|_| CowError::InvalidPath)?;

        let result = unsafe { clonefile(c_src.as_ptr(), c_dest.as_ptr(), 0) };

        if result == 0 {
            Ok(())
        } else {
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
            match errno {
                EPERM => Err(CowError::PermissionDenied),
                ENOTSUP => Err(CowError::NotSupported),
                _ => Err(CowError::KernelRefused { errno }),
            }
        }
    }
}

/// Recover a poisoned cache lock by keeping the cached data.
fn ignore_poison<T>(result: Result<T, std::sync::PoisonError<T>>) -> T {
    result.unwrap_or_else(|e| e.into_inner())
}

impl FsProbe for MacOsProbe {
    fn fs_info(&self, path: &Path) -> Result<FsInfo, YoinkError> {
        if let Some(info) = ignore_poison(self.fs_cache.read()).get(path) {
            return Ok(info.clone());
        }

        let info = FsInfo {
            dev_id: metadata(path)?.dev(),
        };
        ignore_poison(self.fs_cache.write()).insert(path.to_path_buf(), info.clone());
        Ok(info)
    }

    /// Try clonefile and return a structured reason when the caller should fall back.
    fn try_cow_clone(&self, src: &Path, dest: &Path) -> CowResult {
        // Use the source file device, matching clonefile's symlink-following behavior.
        let src_dev = match metadata(src) {
            Ok(meta) => meta.dev(),
            Err(_) => return CowResult::NotAttempted(NotAttemptedReason::UnsupportedFs),
        };

        // Destination does not exist yet, so probe its parent.
        let dest_info = match self.fs_info(parent_or_cwd(dest)) {
            Ok(fsinfo) => fsinfo,
            Err(_) => return CowResult::NotAttempted(NotAttemptedReason::UnsupportedFs),
        };

        // CoW clones require source and destination on the same device.
        if src_dev != dest_info.dev_id {
            return CowResult::NotAttempted(NotAttemptedReason::DifferentVolume);
        }

        // Skip clonefile on devices already known not to support it.
        if let Some(cached_error) = ignore_poison(self.cow_cache.read()).get(&src_dev) {
            return CowResult::NotAttempted(NotAttemptedReason::CachedFailure(
                cached_error.clone(),
            ));
        }

        // clonefile is instant on APFS.
        match self.try_clonefile(src, dest) {
            Ok(()) => CowResult::Cloned,
            Err(cow_error) => {
                // ENOTSUP is device-wide. EPERM and other errors are per-file,
                // so do not poison the device cache for them.
                if matches!(cow_error, CowError::NotSupported) {
                    ignore_poison(self.cow_cache.write()).insert(src_dev, cow_error.clone());
                }
                CowResult::Failed(cow_error)
            }
        }
    }
}

// Deliberately no COPYFILE_STAT: it copies mode, flags (uchg!), and mtime,
// which would make kernel copies preserve metadata that manual copies do not.
// The caller applies mode and times itself so all engines behave the same.
const COPYFILE_ACL: u32 = 1 << 0;
const COPYFILE_XATTR: u32 = 1 << 2;
const COPYFILE_DATA: u32 = 1 << 3;
const COPYFILE_STATE_STATUS_CB: u32 = 6;
const COPYFILE_STATE_STATUS_CTX: u32 = 7;
const COPYFILE_STATE_COPIED: u32 = 8;
const COPYFILE_COPY_DATA: c_int = 4;
const COPYFILE_PROGRESS: c_int = 4;
const COPYFILE_ERR: c_int = 3;
const COPYFILE_CONTINUE: c_int = 0;
const COPYFILE_QUIT: c_int = 2;

struct CopyfileStateGuard(*mut c_void);
impl Drop for CopyfileStateGuard {
    fn drop(&mut self) {
        unsafe {
            copyfile_state_free(self.0);
        }
    }
}

struct KernelCopyCtx<'a> {
    on_progress: &'a mut dyn FnMut(u64), // Called with byte deltas from fcopyfile.
    last_reported: u64,                  // Last cumulative count returned by copyfile_state_get.
}

/// `fcopyfile` progress callback. Converts kernel cumulative bytes into
/// deltas for the Rust closure.
///
/// # Safety
///
/// Must only be invoked by `fcopyfile` with the state registered in
/// [`kernel_copy`]: `ctx` must be null or point to a live `KernelCopyCtx`,
/// and `state` must be the copyfile state this callback was set on. Panics
/// from the closure are caught so nothing unwinds across the C boundary.
unsafe extern "C" fn fcopy_progress_callback(
    what: c_int,
    stage: c_int,
    state: *mut c_void,
    _src: *const c_char,
    _dst: *const c_char,
    ctx: *mut c_void,
) -> c_int {
    // On read or write error, tell fcopyfile to abort and return the error.
    if stage == COPYFILE_ERR {
        return COPYFILE_QUIT;
    }
    if what == COPYFILE_COPY_DATA && stage == COPYFILE_PROGRESS && !ctx.is_null() {
        unsafe {
            let ctx = &mut *(ctx as *mut KernelCopyCtx);
            let mut bytes_copied: i64 = 0;
            if copyfile_state_get(
                state,
                COPYFILE_STATE_COPIED,
                &mut bytes_copied as *mut i64 as *mut c_void,
            ) != 0
            {
                return COPYFILE_CONTINUE;
            }
            let current = bytes_copied.max(0) as u64;
            let delta = current.saturating_sub(ctx.last_reported);
            if delta > 0 {
                // A panic must not unwind across the C boundary (that aborts
                // the process). Abort the copy instead; fcopyfile reports
                // ECANCELED which the caller surfaces as an error.
                let report = catch_unwind(AssertUnwindSafe(|| (ctx.on_progress)(delta)));
                if report.is_err() {
                    return COPYFILE_QUIT;
                }
                ctx.last_reported = current;
            }
        }
    }
    COPYFILE_CONTINUE
}

/// The macOS `fcopyfile` engine; see [`crate::platform::kernel_copy`] for
/// the cross-platform contract.
pub fn kernel_copy(
    src: &File,
    dest: &File,
    copy_acl: bool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<u64> {
    let flags = COPYFILE_DATA | COPYFILE_XATTR | if copy_acl { COPYFILE_ACL } else { 0 };
    unsafe {
        let raw_state = copyfile_state_alloc();
        if raw_state.is_null() {
            return Err(io::Error::last_os_error());
        }
        let state = CopyfileStateGuard(raw_state);

        let mut ctx = KernelCopyCtx {
            on_progress,
            last_reported: 0,
        };

        if copyfile_state_set(
            state.0,
            COPYFILE_STATE_STATUS_CB,
            fcopy_progress_callback as *const c_void,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }

        if copyfile_state_set(
            state.0,
            COPYFILE_STATE_STATUS_CTX,
            &mut ctx as *mut KernelCopyCtx as *const c_void,
        ) != 0
        {
            return Err(io::Error::last_os_error());
        }

        let result = fcopyfile(src.as_raw_fd(), dest.as_raw_fd(), state.0, flags);

        if result != 0 {
            return Err(io::Error::last_os_error());
        }

        // Prefer the kernel's final byte count. Source metadata is only a
        // fallback because the copy already succeeded.
        let mut copied: i64 = -1;
        if copyfile_state_get(
            state.0,
            COPYFILE_STATE_COPIED,
            &mut copied as *mut i64 as *mut c_void,
        ) == 0
            && copied >= 0
        {
            return Ok(copied as u64);
        }
        Ok(src.metadata().map(|m| m.len()).unwrap_or(0))
    }
}
