use std::io;
use std::path::PathBuf;
use thiserror::Error;

// CoW error types

/// CoW errors specific enough for fallback and per-device caching.
#[derive(Debug, Clone)]
pub enum CowError {
    NotSupported,
    PermissionDenied,
    FileTypeUnsupported,
    CrossSubvolume,
    InvalidPath,
    KernelRefused { errno: i32 },
}

/// Why CoW was skipped before calling clonefile.
#[derive(Debug)]
pub enum NotAttemptedReason {
    DifferentVolume,
    UnsupportedFs,
    CachedFailure(CowError),
}

/// Result from FsProbe::try_cow_clone. Callers do not manage the CoW cache.
#[derive(Debug)]
pub enum CowResult {
    Cloned,
    NotAttempted(NotAttemptedReason),
    Failed(CowError),
}

// Main error type

#[derive(Error, Debug)]
pub enum YoinkError {
    // Source Problems
    #[error("Source not found: {path}")]
    NotFound { path: PathBuf },

    #[error("Not a regular file: '{path}'")]
    NotAFile { path: PathBuf },

    #[error("Expected directory, got '{file}' file")]
    NotADirectory { file: PathBuf },

    #[error("Trying to copy/move to itself: '{path}'")]
    SourceIsDestination { path: PathBuf },

    // Destination Problems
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

    // Permission Error
    #[error("Permission denied ({operation}): {path}")]
    PermissionDenied {
        path: PathBuf,
        operation: &'static str,
    },

    // Disk/Space Errors
    #[error(
        "Not enough space: need {required} bytes, only {available} available (1GB safety reserve)"
    )]
    NotEnoughSpace { required: u64, available: u64 },

    // Move Errors
    #[error(
        "refusing to delete '{src}': {skipped} entries were not copied (special or filtered files); copied data remains at '{dest}'"
    )]
    MoveIncomplete {
        src: PathBuf,
        dest: PathBuf,
        skipped: usize,
    },

    // Clipboard Errors
    #[error("Clipboard is empty")]
    ClipboardEmpty,

    #[error("Clipboard file is corrupt: '{path}', run 'yoink clear' to reset it")]
    ClipboardCorrupt { path: PathBuf },

    #[error("clipboard already staged for {staged}; paste it or run 'yoink clear' first")]
    ClipboardOperationMismatch { staged: &'static str },

    #[error("Could not locate the user cache directory")]
    CacheDirNotFound,

    // Operation Errors
    #[error("User cancelled the operation")]
    Cancelled,

    #[error("Invalid path: '{path}'")]
    InvalidPath { path: PathBuf },

    // IO Wrapper
    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    #[error("Directory traversal error: {0}")]
    WalkDir(#[from] walkdir::Error),

    #[error("JSON serialization error: {0}")]
    SerdeJson(#[from] serde_json::Error),
}
