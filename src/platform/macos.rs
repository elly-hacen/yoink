use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, YoinkError};
use nix::libc::{c_char, c_int};
use nix::sys::statfs::statfs;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

// ── clonefile FFI ──

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    unsafe fn clonefile(src: *const c_char, dest: *const c_char, flags: u32) -> c_int;
}

// ── MacOsProbe ──

pub struct MacOsProbe {
    /// Negative-only cache: maps dev_id → CowError for failed devices.
    cow_cache: RefCell<HashMap<u64, CowError>>,
}

impl MacOsProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RefCell::new(HashMap::new()),
        }
    }

    /// Call macOS clonefile() syscall. Returns Ok(()) on success, CowError on failure.
    fn try_clonefile(&self, src: &Path, dest: &Path) -> Result<(), CowError> {
        let c_src =
            CString::new(src.as_os_str().as_bytes()).map_err(|_| CowError::FileTypeUnsupported)?;
        let c_dest =
            CString::new(dest.as_os_str().as_bytes()).map_err(|_| CowError::FileTypeUnsupported)?;

        let result = unsafe { clonefile(c_src.as_ptr(), c_dest.as_ptr(), 0) };

        if result == 0 {
            Ok(())
        } else {
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1);
            match errno {
                1 => Err(CowError::PermissionDenied), // EPERM
                95 => Err(CowError::NotSupported),    // ENOTSUP
                _ => Err(CowError::KernelRefused { errno }),
            }
        }
    }
}

impl FsProbe for MacOsProbe {
    fn detect(&self, path: &Path) -> Result<FsInfo, YoinkError> {
        let filesystem_info = statfs(path);
        let meta = metadata(path)?;
        let dev_id = meta.dev();

        match filesystem_info {
            Ok(statfs) => Ok(FsInfo {
                fs_type: statfs.filesystem_type_name().to_string(),
                dev_id,
            }),

            Err(_) => Err(YoinkError::FilesystemDetectionFailed {
                path: path.to_path_buf(),
            }),
        }
    }

    fn cow_attempt(&self, src: &Path, dest: &Path) -> CowResult {
        // TODO: You implement this!
        //
        // The logic flow (from the architecture doc):
        //
        // 1. Detect both paths (call self.detect() on src and dest)
        //    - If either fails, return CowResult::NotAttempted(UnsupportedFs)
        //
        // 2. Check if same volume (compare dev_id)
        //    - If different, return CowResult::NotAttempted(DifferentVolume)
        //
        // 3. Check negative cache (self.cow_cache)
        //    - If src dev_id is in cache, return CowResult::NotAttempted(CachedFailure(cached_error))
        //
        // 4. Attempt clonefile via self.try_clonefile(src, dest)
        //    - Ok(()) → return CowResult::Cloned
        //    - Err(cow_error) → insert into cache, return CowResult::Failed(cow_error)
        //
        // Remember: Success is NEVER cached. Only failures are cached per dev_id.

        todo!("Implement cow_attempt() — see comments above for guidance")
    }
}
