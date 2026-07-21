//! Platform abstraction: filesystem probing for CoW decisions and the
//! kernel-assisted copy engine, with one implementation per OS.

use crate::error::{CowResult, YoinkError};
use std::{fs::File, io, path::Path};

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
pub mod windows;

/// Filesystem information used for CoW decisions.
#[derive(Debug, Clone)]
pub struct FsInfo {
    /// Device ID for same-volume checks.
    pub dev_id: u64,
}

/// Probe interface for real platform logic and test doubles.
/// `FsProbe` owns CoW detection, caching, and clone attempts.
pub trait FsProbe {
    /// Filesystem facts for `path`, cached per path.
    ///
    /// # Errors
    ///
    /// I/O errors from statting `path`.
    fn fs_info(&self, path: &Path) -> Result<FsInfo, YoinkError>;

    /// Single entry point for CoW checks, cache lookup, and clone attempts.
    /// Not attempting (wrong device, cached failure) is a normal outcome,
    /// which is why this returns [`CowResult`] rather than `Result`.
    fn try_cow_clone(&self, src: &Path, dest: &Path) -> CowResult;
}

/// The [`FsProbe`] implementation for the current platform.
pub fn create_probe() -> impl FsProbe {
    #[cfg(target_os = "macos")]
    {
        macos::MacOsProbe::new()
    }

    #[cfg(target_os = "linux")]
    {
        linux::LinuxProbe::new()
    }

    #[cfg(target_os = "windows")]
    {
        windows::WindowsProbe::new()
    }
}

/// Copy file contents (and xattrs, plus ACLs when `copy_acl`) between open
/// handles using the platform's fastest mechanism. Does NOT copy mode or
/// timestamps; the caller applies those uniformly across all engines.
///
/// # Errors
///
/// `ErrorKind::Unsupported` on platforms without a kernel engine (the
/// caller falls back to the manual copy), or the raw OS error otherwise.
pub fn kernel_copy(
    src: &File,
    dest: &File,
    copy_acl: bool,
    on_progress: &mut dyn FnMut(u64),
) -> io::Result<u64> {
    #[cfg(target_os = "macos")]
    {
        macos::kernel_copy(src, dest, copy_acl, on_progress)
    }

    #[cfg(not(target_os = "macos"))]
    {
        let _ = (src, dest, copy_acl, on_progress);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not yet implemented",
        ))
    }
}
