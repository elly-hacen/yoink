//! Error types for every yoink operation, plus the structured CoW outcome
//! used by the platform probes.

use std::io;
use std::path::PathBuf;
use thiserror::Error;

/// CoW errors specific enough for fallback and per-device caching.
#[derive(Debug, Clone)]
pub enum CowError {
    /// The filesystem cannot clone at all (`ENOTSUP`); device-wide.
    NotSupported,
    /// The kernel refused this clone with `EPERM`; per-file, not cached.
    PermissionDenied,
    /// The source file type cannot be cloned.
    FileTypeUnsupported,
    /// Source and destination sit on different subvolumes of one device.
    CrossSubvolume,
    /// A path contained an interior NUL and cannot cross the FFI boundary.
    InvalidPath,
    /// Any other clone failure, with the raw `errno` for diagnostics.
    KernelRefused {
        /// Raw OS error number from the failed clone call.
        errno: i32,
    },
}

/// Why CoW was skipped before calling clonefile.
#[derive(Debug)]
pub enum NotAttemptedReason {
    /// Source and destination are on different devices.
    DifferentVolume,
    /// The destination filesystem could not be probed.
    UnsupportedFs,
    /// This device already failed a clone; the cached error explains why.
    CachedFailure(CowError),
}

/// Result from [`FsProbe::try_cow_clone`](crate::FsProbe::try_cow_clone).
/// Callers do not manage the CoW cache.
#[derive(Debug)]
pub enum CowResult {
    /// The clone succeeded; the destination exists and is complete.
    Cloned,
    /// Cloning was skipped before touching the kernel (see the reason).
    NotAttempted(NotAttemptedReason),
    /// The kernel refused the clone; fall back to a regular copy.
    Failed(CowError),
}

/// Every error a yoink operation can produce.
///
/// Display strings are user-facing; `main` prints them verbatim behind an
/// `Error:` prefix.
#[derive(Error, Debug)]
pub enum YoinkError {
    #[error("Source not found: {path}")]
    NotFound { path: PathBuf },

    #[error("Not a regular file: '{path}'")]
    NotAFile { path: PathBuf },

    #[error("Expected directory, got '{file}' file")]
    NotADirectory { file: PathBuf },

    #[error("Trying to copy/move to itself: '{path}'")]
    SourceIsDestination { path: PathBuf },

    #[error("Destination '{dest}' already exists (source: '{src}')")]
    DestinationExists { src: PathBuf, dest: PathBuf },

    #[error("'{directory}' doesn't exist, pass --parents (-p) to create it")]
    ParentNotFound { directory: PathBuf },

    #[error("Can't write to destination {destination}")]
    DestinationReadOnly { destination: PathBuf },

    #[error("Cannot overwrite directory '{dest}' with non-directory '{src}'")]
    OverwriteDirWithNonDir { src: PathBuf, dest: PathBuf },

    #[error("Cannot overwrite non-directory '{dest}' with directory '{src}'")]
    OverwriteNonDirWithDir { src: PathBuf, dest: PathBuf },

    #[error("Permission denied ({operation}): {path}")]
    PermissionDenied {
        path: PathBuf,
        operation: &'static str,
    },

    #[error(
        "Not enough space: need {required} bytes, only {available} available (1GB safety reserve)"
    )]
    NotEnoughSpace { required: u64, available: u64 },

    #[error(
        "refusing to delete '{src}': {skipped} entries were not copied (special or filtered files); copied data remains at '{dest}'"
    )]
    MoveIncomplete {
        src: PathBuf,
        dest: PathBuf,
        skipped: usize,
    },

    #[error("Clipboard is empty")]
    ClipboardEmpty,

    #[error("Clipboard file is corrupt: '{path}', run 'yoink clear' to reset it")]
    ClipboardCorrupt { path: PathBuf },

    #[error("clipboard already staged for {staged}; paste it or run 'yoink clear' first")]
    ClipboardOperationMismatch { staged: &'static str },

    #[error("Could not locate the user cache directory")]
    CacheDirNotFound,

    #[error("User cancelled the operation")]
    Cancelled,

    #[error("Invalid path: '{path}'")]
    InvalidPath { path: PathBuf },

    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    #[error("Directory traversal error: {0}")]
    WalkDir(#[from] walkdir::Error),

    #[error("JSON serialization error: {0}")]
    SerdeJson(#[from] serde_json::Error),
}
