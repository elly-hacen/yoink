//! File-based clipboard for the stage/paste workflow.
//!
//! State is one JSON file under the user cache directory, written
//! atomically (temp file + rename) and guarded by an advisory file lock so
//! concurrent yoink processes cannot lose each other's updates.

use crate::YoinkError;
use dirs::cache_dir;
use serde::{Deserialize, Serialize};
use serde_json::{from_str, to_string};
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::time::SystemTime;
use std::{fs, path::PathBuf};

/// What a paste does with the staged entries: copy them or move them.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// Paste copies the entries; they stay staged afterwards.
    Copy,
    /// Paste moves the entries and unstages the ones that moved.
    Cut,
}

impl Operation {
    /// Lowercase name for user-facing messages (`copy` / `cut`).
    pub fn label(self) -> &'static str {
        match self {
            Operation::Copy => "copy",
            Operation::Cut => "cut",
        }
    }
}

/// Staged entries plus the [`Operation`] a paste will perform on them.
#[derive(Serialize, Deserialize)]
pub struct Clipboard {
    operation: Operation,
    entries: Vec<PathBuf>,
    timestamp: SystemTime,
}

impl Clipboard {
    /// Clipboard staged now, timestamped with the current time.
    pub fn new(operation: Operation, entries: Vec<PathBuf>) -> Self {
        Self {
            operation,
            entries,
            timestamp: SystemTime::now(),
        }
    }

    /// The operation a paste will perform.
    pub fn operation(&self) -> Operation {
        self.operation
    }

    /// All staged paths, in staging order.
    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    /// The staged path at `index`, if it exists.
    pub fn get(&self, index: usize) -> Option<&Path> {
        self.entries.get(index).map(PathBuf::as_path)
    }
}

/// Return the clipboard path and create its private cache directory if needed.
fn writable_clipboard_path() -> Result<PathBuf, YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    let parent = clipboard_file_path
        .parent()
        .ok_or_else(|| YoinkError::InvalidPath {
            path: clipboard_file_path.clone(),
        })?;
    // The clipboard stores local paths, so keep the cache dir owner-only.
    // recursive() keeps this harmless when the directory already exists.
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(parent)?;
    Ok(clipboard_file_path)
}

/// OpenOptions for owner-only writes on Unix.
fn owner_only_open_opts() -> fs::OpenOptions {
    let mut opts = fs::OpenOptions::new();
    opts.write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts
}

/// Lock the clipboard while a command reads, changes, and saves it.
/// Without this, two processes can load the same state and one save can
/// lose the other's update.
/// The lock releases when the returned File is dropped.
fn lock_clipboard() -> Result<fs::File, YoinkError> {
    let lock_path = writable_clipboard_path()?.with_extension("lock");
    let lock_file = owner_only_open_opts().create(true).open(&lock_path)?;
    // Tell the user why nothing is happening instead of hanging silently;
    // a paste can hold this lock for the length of a large copy.
    if let Err(e) = lock_file.try_lock() {
        match e {
            fs::TryLockError::WouldBlock => {
                eprintln!("waiting for clipboard lock (another yoink is running)...");
                lock_file.lock()?;
            }
            fs::TryLockError::Error(err) => return Err(err.into()),
        }
    }
    Ok(lock_file)
}

/// Persist the clipboard atomically (temp file + rename).
///
/// # Errors
///
/// I/O failures writing the cache directory, and serialization failures.
pub fn save(clipboard: &Clipboard) -> Result<(), YoinkError> {
    let clipboard_file_path = writable_clipboard_path()?;

    let json = to_string(clipboard)?;
    let tmp_path = clipboard_file_path.with_extension("json.tmp");

    // Clean up a stale temp file from a crashed save. create_new still
    // refuses to follow a new file or symlink that appears after this.
    let _ = fs::remove_file(&tmp_path);
    let mut tmp_file = owner_only_open_opts().create_new(true).open(&tmp_path)?;
    let write_result = tmp_file
        .write_all(json.as_bytes())
        // Sync the temp file before rename so a crash cannot leave a
        // truncated clipboard file at the final path.
        .and_then(|_| tmp_file.sync_all())
        .and_then(|_| fs::rename(&tmp_path, &clipboard_file_path));
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(write_result?)
}

/// Load the persisted clipboard.
///
/// # Errors
///
/// [`YoinkError::ClipboardEmpty`] when no clipboard file exists, and
/// [`YoinkError::ClipboardCorrupt`] when it cannot be parsed.
pub fn load() -> Result<Clipboard, YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    let contents = match fs::read_to_string(&clipboard_file_path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(YoinkError::ClipboardEmpty);
        }
        Err(e) => return Err(YoinkError::Io(e)),
    };

    // Treat bad JSON as a recoverable clipboard problem with a clear reset path.
    let clipboard = from_str(&contents).map_err(|_| YoinkError::ClipboardCorrupt {
        path: clipboard_file_path,
    })?;
    Ok(clipboard)
}

/// Location of the clipboard file inside the user cache directory.
///
/// # Errors
///
/// [`YoinkError::CacheDirNotFound`] when the platform reports no cache dir.
pub fn clipboard_path() -> Result<PathBuf, YoinkError> {
    match cache_dir() {
        Some(path) => Ok(path.join("yoink").join("clipboard.json")),
        None => Err(YoinkError::CacheDirNotFound),
    }
}

/// Remove the clipboard file WITHOUT taking the lock. Only for callers that
/// already hold it (paste, clear); everyone else wants `clear`.
fn clear_unlocked() -> Result<(), YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    match fs::remove_file(clipboard_file_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(YoinkError::Io(e)),
    }
}

/// Clear the clipboard, locking so another process cannot restore old state
/// with a concurrent save.
pub fn clear() -> Result<(), YoinkError> {
    let _lock = lock_clipboard()?;
    clear_unlocked()
}

/// Add `sources` to the clipboard for a later paste.
///
/// # Errors
///
/// [`YoinkError::NotFound`] for a path that does not exist, and
/// [`YoinkError::ClipboardOperationMismatch`] when entries staged for the
/// other operation are already present.
pub fn stage(sources: Vec<PathBuf>, operation: Operation) -> Result<(), YoinkError> {
    // Store absolute paths because paste may run from a different directory.
    // Validate now: a typo should fail at stage time, not at paste time in
    // some other directory.
    let mut absolute = Vec::with_capacity(sources.len());
    for path in sources {
        if path.symlink_metadata().is_err() {
            return Err(YoinkError::NotFound { path });
        }
        let abs = std::path::absolute(&path)
            .map_err(|_| YoinkError::InvalidPath { path: path.clone() })?;
        absolute.push(abs);
    }

    // Keep load, merge, and save under one lock.
    let _lock = lock_clipboard()?;
    let mut entries = match load() {
        Ok(existing) => {
            // Do not mix copy and cut entries. A copied file should not
            // become a move because a later command used yx.
            if !existing.entries().is_empty() && existing.operation() != operation {
                return Err(YoinkError::ClipboardOperationMismatch {
                    staged: existing.operation().label(),
                });
            }
            existing.entries().to_vec()
        }
        Err(YoinkError::ClipboardEmpty) => vec![],
        Err(e) => return Err(e),
    };
    entries.extend(absolute);
    save(&Clipboard::new(operation, entries))
}

/// Print the staged operation, age, and indexed entries to stdout.
///
/// # Errors
///
/// [`YoinkError::ClipboardEmpty`] when nothing is staged; the caller turns
/// that into a friendly message rather than an error.
pub fn list() -> Result<(), YoinkError> {
    let cb = load()?;
    match human_age(cb.timestamp) {
        Some(age) => println!("Operation: {:?} (staged {})", cb.operation(), age),
        None => println!("Operation: {:?}", cb.operation()),
    }
    println!("{:<6} Path", "Index");
    for (index, entry) in cb.entries().iter().enumerate() {
        println!("  {:<4} {}", index, entry.display());
    }
    Ok(())
}

fn human_age(ts: SystemTime) -> Option<String> {
    let secs = ts.elapsed().ok()?.as_secs();
    Some(match secs {
        0..60 => format!("{}s ago", secs),
        60..3600 => format!("{}m ago", secs / 60),
        3600..86400 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86400),
    })
}

/// Paste selected entries into the current directory.
///
/// Returns `true` when every selected entry pasted; per-entry problems are
/// reported to stderr and reflected in the flag so the caller sets the
/// exit code.
///
/// # Errors
///
/// [`YoinkError::ClipboardEmpty`] when nothing is staged, plus lock and
/// I/O failures. Per-entry copy or move failures are not errors; they
/// surface through the returned flag.
pub fn paste(
    indexes: Vec<usize>,
    copy_entry: &dyn Fn(&Path, &Path) -> bool,
    move_entry: &dyn Fn(&Path, &Path) -> bool,
) -> Result<bool, YoinkError> {
    // Keep load, paste, and clipboard update under one lock.
    let _lock = lock_clipboard()?;
    let cb = load()?;
    let current_dir = std::env::current_dir()?;

    let mut all_ok = true;

    // Keep original indexes so cut paste removes only successful entries.
    let selected: Vec<(usize, &Path)> = if indexes.is_empty() {
        cb.entries()
            .iter()
            .enumerate()
            .map(|(i, p)| (i, p.as_path()))
            .collect()
    } else {
        let mut selected = Vec::new();
        for &i in &indexes {
            match cb.get(i) {
                Some(entry) => selected.push((i, entry)),
                None => {
                    eprintln!("Error: index {} is out of range", i);
                    all_ok = false;
                }
            }
        }
        selected
    };

    if selected.is_empty() {
        if cb.entries().is_empty() {
            return Err(YoinkError::ClipboardEmpty);
        }
        // All given indexes were invalid; errors are already printed.
        return Ok(false);
    }

    let mut pasted: HashSet<usize> = HashSet::new();
    for (index, entry) in &selected {
        let file_name = match entry.file_name() {
            Some(name) => name,
            None => {
                eprintln!("Error: invalid path {}", entry.display());
                all_ok = false;
                continue;
            }
        };
        let dest = current_dir.join(file_name);
        let ok = match cb.operation() {
            Operation::Copy => copy_entry(entry, &dest),
            Operation::Cut => move_entry(entry, &dest),
        };
        if ok {
            pasted.insert(*index);
        } else {
            all_ok = false;
        }
    }

    // For cut, remove only entries that moved. Failed or skipped
    // entries stay staged.
    if cb.operation() == Operation::Cut && !pasted.is_empty() {
        let remaining: Vec<PathBuf> = cb
            .entries()
            .iter()
            .enumerate()
            .filter(|(i, _)| !pasted.contains(i))
            .map(|(_, entry)| entry.clone())
            .collect();
        let update = if remaining.is_empty() {
            clear_unlocked()
        } else {
            save(&Clipboard::new(Operation::Cut, remaining))
        };
        if let Err(e) = update {
            eprintln!("Error: updating clipboard: {}", e);
            all_ok = false;
        }
    }

    Ok(all_ok)
}
