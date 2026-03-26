use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, NotAttemptedReason, YoinkError};
use nix::libc::{ENOTSUP, EPERM};
use nix::libc::{c_char, c_int};
use nix::sys::statfs::statfs;
use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::fs::metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::{fs::File, io, os::unix::io::AsRawFd};

// clonefile FFI
#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    unsafe fn clonefile(src: *const c_char, dest: *const c_char, flags: u32) -> c_int;

    // fcopyfile API
    unsafe fn copyfile_state_alloc() -> *mut c_void;
    unsafe fn copyfile_state_free(state: *mut c_void) -> c_int;
    unsafe fn copyfile_state_set(state: *mut c_void, flag: u32, value: *const c_void) -> c_int;
    unsafe fn copyfile_state_get(state: *mut c_void, flag: u32, dst: *mut c_void) -> c_int;
    unsafe fn fcopyfile(from: c_int, to: c_int, state: *mut c_void, flags: u32) -> c_int;
}

// MacOsProbe
pub struct MacOsProbe {
    /// Negative-only cache: maps dev_id -> CowError for failed devices.
    cow_cache: RwLock<HashMap<u64, CowError>>,
    fs_cache: RwLock<HashMap<PathBuf, FsInfo>>,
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
        let c_src =
            CString::new(src.as_os_str().as_bytes()).map_err(|_| CowError::InvalidPath)?;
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

impl FsProbe for MacOsProbe {
    fn detect(&self, path: &Path) -> Result<FsInfo, YoinkError> {
        if let Some(info) = self.fs_cache.read().unwrap().get(path) {
            return Ok(info.clone());
        }

        let filesystem_info = statfs(path);

        let meta = metadata(path)?;
        let dev_id = meta.dev();

        match filesystem_info {
            Ok(statfs) => {
                let info = FsInfo {
                    fs_type: statfs.filesystem_type_name().to_string(),
                    dev_id,
                };
                self.fs_cache
                    .write()
                    .unwrap()
                    .insert(path.to_path_buf(), info.clone());
                Ok(info)
            }

            Err(_) => Err(YoinkError::FilesystemDetectionFailed {
                path: path.to_path_buf(),
            }),
        }
    }

    /// An instant CoW clone: detect filesystems, check cache, call clonefile().
    /// Falls through gracefully so the caller can fall back to buffered copy.
    fn cow_attempt(&self, src: &Path, dest: &Path) -> CowResult {
        // Detect filesystem info for both paths (need dev_id for volume comparison)
        let src_info = match self.detect(src.parent().unwrap_or(Path::new("."))) {
            Ok(fsinfo) => fsinfo,
            Err(_) => return CowResult::NotAttempted(NotAttemptedReason::UnsupportedFs),
        };

        // Detect dest's PARENT — dest doesn't exist yet
        let dest_parent = dest.parent().unwrap_or(Path::new("."));
        let dest_info = match self.detect(dest_parent) {
            Ok(fsinfo) => fsinfo,
            Err(_) => return CowResult::NotAttempted(NotAttemptedReason::UnsupportedFs),
        };

        // CoW only works on the same volume — different devices can't share blocks
        if src_info.dev_id != dest_info.dev_id {
            return CowResult::NotAttempted(NotAttemptedReason::DifferentVolume);
        }

        // Skip syscall if this device already failed (e.g. FAT32 USB drive)
        if let Some(cached_error) = self.cow_cache.read().unwrap().get(&src_info.dev_id) {
            return CowResult::NotAttempted(NotAttemptedReason::CachedFailure(
                cached_error.clone(),
            ));
        }

        // clonefile() — instant on APFS, cache failure for next time
        match self.try_clonefile(src, dest) {
            Ok(()) => CowResult::Cloned,
            Err(cow_error) => {
                self.cow_cache
                    .write()
                    .unwrap()
                    .insert(src_info.dev_id, cow_error.clone());
                CowResult::Failed(cow_error)
            }
        }
    }
}

const COPYFILE_ALL: u32 = 0x0F; // DATA | STAT | XATTR | ACL
const COPYFILE_STATE_STATUS_CB: u32 = 6;
const COPYFILE_STATE_STATUS_CTX: u32 = 7;
const COPYFILE_STATE_COPIED: u32 = 8;
const COPYFILE_COPY_DATA: c_int = 4;
const COPYFILE_PROGRESS: c_int = 4;
const COPYFILE_CONTINUE: c_int = 0;

// kernel copy
struct CopyfileStateGuard(*mut c_void);
impl Drop for CopyfileStateGuard {
    fn drop(&mut self) {
        unsafe { copyfile_state_free(self.0); }
    }
}

struct KernelCopyCtx<'a> {
    on_progress: &'a mut dyn FnMut(u64), // raw pointer to the Rust closure that updates the progress bar
    last_reported: u64, // tracks cumulative bytes so we can compute the delta each callback
}

/// C callback invoked by fcopyfile during data copy.
/// Reads cumulative bytes from state, computes delta, calls Rust closure.
unsafe extern "C" fn fcopy_progress_db(
    what: c_int,
    stage: c_int,
    state: *mut c_void,
    _src: *const c_char,
    _dst: *const c_char,
    ctx: *mut c_void,
) -> c_int {
    if what == COPYFILE_COPY_DATA && stage == COPYFILE_PROGRESS && !ctx.is_null() {
        unsafe {
            let ctx = &mut *(ctx as *mut KernelCopyCtx);
            let mut bytes_copied: i64 = 0;
            copyfile_state_get(
                state,
                COPYFILE_STATE_COPIED,
                &mut bytes_copied as *mut i64 as *mut c_void,
            );
            let current = bytes_copied as u64;
            let delta = current - ctx.last_reported;
            if delta > 0 {
                (ctx.on_progress)(delta);
                ctx.last_reported = current;
            }
        }
    }
    COPYFILE_CONTINUE
}

pub fn kernel_copy(src: &File, dest: &File, on_progress: &mut dyn FnMut(u64)) -> io::Result<u64> {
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
            fcopy_progress_db as *const c_void,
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

        let result = fcopyfile(src.as_raw_fd(), dest.as_raw_fd(), state.0, COPYFILE_ALL);

        if result != 0 {
            return Err(io::Error::last_os_error());
        }

        let src_len = src.metadata()?.len();
        Ok(src_len)
    }
}
