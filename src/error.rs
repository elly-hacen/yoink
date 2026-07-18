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

/// Result from FsProbe::cow_attempt. Callers do not manage the CoW cache.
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

    #[error("Parent directory '{directory}' doesn't exist")]
    DestinationNotFound { directory: PathBuf },

    #[error("'{directory}' doesn't exist, pass --parents (-p) to create it")]
    ParentNotFound { directory: PathBuf },

    #[error("Can't write to destination {destination}")]
    DestinationReadOnly { destination: PathBuf },

    // Permission Error
    #[error("Permission denied ({operation}): {path}")]
    PermissionDenied {
        path: PathBuf,
        operation: &'static str,
    },

    // Disk/Space Errors
    #[error("Not enough space: need {required} bytes, only {available} available")]
    NotEnoughSpace { required: u64, available: u64 },

    #[error("Source '{src}' & destination '{dest}' on different volumes")]
    CrossDevice { src: PathBuf, dest: PathBuf },

    // CoW Errors
    #[error("CoW clone failed for '{src}' -> '{dest}': {error:?}")]
    CoWCloneFailed {
        src: PathBuf,
        dest: PathBuf,
        error: CowError,
    },

    // Clipboard Errors
    #[error("Clipboard is empty")]
    ClipboardEmpty,

    #[error("Clipboard file is corrupt: '{path}', run 'yoink clear' to reset it")]
    ClipboardCorrupt { path: PathBuf },

    #[error("Could not locate the user cache directory")]
    CacheDirNotFound,

    #[error("Clipboard item missing: {path}")]
    ClipboardItemMissing { path: PathBuf },

    #[error("Clipboard item modified since cut: {path}")]
    ClipboardItemModified { path: PathBuf },

    // Filesystem Detection
    #[error("Failed to detect filesystem for: {path}")]
    FilesystemDetectionFailed { path: PathBuf },

    // Operation Errors
    #[error("User cancelled the operation")]
    Cancelled,

    #[error("Operation was interrupted (SIGINT)")]
    Interrupted,

    #[error("Path contains invalid characters: '{path}'")]
    InvalidPath { path: String },

    #[error("Path too long '({len}) bytes', max 1024: '{path}'")]
    PathTooLong { path: String, len: usize },

    // IO Wrapper
    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    #[error("Directory traversal error: {0}")]
    WalkDir(#[from] walkdir::Error),

    #[error("JSON serialization error: {0}")]
    SerdeJson(#[from] serde_json::Error),
}
