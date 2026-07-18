use crate::error::{CowResult, YoinkError};
use std::{fs::File, io, path::Path};

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "linux")]
pub mod linux;

#[cfg(target_os = "windows")]
pub mod windows;

// Filesystem information

/// Filesystem information used for display and CoW decisions.
#[derive(Debug, Clone)]
pub struct FsInfo {
    /// Filesystem type name for display only.
    /// All logic branches on dev_id and CowResult.
    pub fs_type: String,
    /// Device ID for same-volume checks
    pub dev_id: u64,
}

// Filesystem probe trait

/// Probe interface for real platform logic and test doubles.
/// FsProbe owns CoW detection, caching, and clone attempts.
pub trait FsProbe {
    fn detect(&self, path: &Path) -> Result<FsInfo, YoinkError>;

    /// Single entry point for CoW checks, cache lookup, and clone attempts.
    fn cow_attempt(&self, src: &Path, dest: &Path) -> CowResult;
}

// Platform probe constructor

/// Returns the platform-specific FsProbe implementation.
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

pub fn kernel_copy(src: &File, dest: &File, on_progress: &mut dyn FnMut(u64)) -> io::Result<u64> {
    #[cfg(target_os = "macos")]
    {
        macos::kernel_copy(src, dest, on_progress)
    }

    #[cfg(target_os = "linux")]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not yet implemented",
        ))
    }

    #[cfg(target_os = "windows")]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "not yet implemented",
        ))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "unsupported platform",
        ))
    }
}
