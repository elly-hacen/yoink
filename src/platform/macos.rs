use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, NotAttemptedReason, YoinkError};
use nix::libc::{ENOTSUP, EPERM};
use nix::libc::{c_char, c_int};
use nix::sys::statfs::statfs;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CString;
use std::fs::metadata;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
// clonefile FFI

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    unsafe fn clonefile(src: *const c_char, dest: *const c_char, flags: u32) -> c_int;
}

// MacOsProbe

pub struct MacOsProbe {
    /// Negative-only cache: maps dev_id → CowError for failed devices.
    cow_cache: RefCell<HashMap<u64, CowError>>,
    fs_cache: RwLock<HashMap<PathBuf, FsInfo>>,
}

impl MacOsProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RefCell::new(HashMap::new()),
            fs_cache: RwLock::new(HashMap::new()),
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
        let cache = self.cow_cache.borrow();
        if let Some(cached_error) = cache.get(&src_info.dev_id) {
            return CowResult::NotAttempted(NotAttemptedReason::CachedFailure(
                cached_error.clone(),
            ));
        }
        drop(cache); // release immutable borrow before we might need borrow_mut

        // Try clonefile() — instant on APFS, cache failure for next time
        match self.try_clonefile(src, dest) {
            Ok(()) => CowResult::Cloned,
            Err(cow_error) => {
                self.cow_cache
                    .borrow_mut()
                    .insert(src_info.dev_id, cow_error.clone());
                CowResult::Failed(cow_error)
            }
        }
    }
}
