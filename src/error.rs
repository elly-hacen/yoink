use std::io;
use std::path::PathBuf;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum YoinkError {
    // Source Problems
    #[error("Source not found: {path}")]
    NotFound { path: PathBuf },

    #[error("Expected file, got a dir '{directory}'")]
    NotAFile { directory: PathBuf },

    #[error("Expected directory, got '{file}' file")]
    NotADirectory { file: PathBuf },

    #[error("Trying to copy/move to itself: '{path}'")]
    SourceIsDestination { path: PathBuf },

    // Destination Problems
    #[error("Cannot copy {src} to {dest}: destination already exists")]
    DestinationExists { src: PathBuf, dest: PathBuf },

    #[error("Parent directory '{directory}' doesn't exist")]
    DestinationNotFound { directory: PathBuf },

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

    // macOS specific errors
    #[error("clonefile() failed for '{src}' -> '{dest}' (errno: {errno})")]
    CloneFileFailed {
        src: PathBuf,
        dest: PathBuf,
        errno: i32,
    },

    #[error("copyfile() syscall failed for '{src}' -> '{dest}' (errno: {errno})")]
    CopyFileFailed {
        src: PathBuf,
        dest: PathBuf,
        errno: i32,
    },

    #[error("Failed to copy extended attributes/resource fork: '{path}'")]
    ResourceForkError { path: PathBuf },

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
}

pub fn error_msg(errno: i32) -> &'static str {
    match errno {
        1 => "EPERM - Operation not permitted",
        2 => "ENOENT - No such file or directory",
        13 => "EACCES - Permission denied",
        17 => "EEXIST - File exists",
        18 => "EXDEV - Cross device link",
        28 => "ENOSPC - No space left on device",
        _ => "Unknown error",
    }
}
