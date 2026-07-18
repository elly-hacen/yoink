use crate::util::die;
use crate::YoinkError;
use dirs::cache_dir;
use serde::{Deserialize, Serialize};
use serde_json::{from_str, to_string};
use std::io::Write;
use std::time::SystemTime;
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Copy,
    Cut,
}

#[derive(Serialize, Deserialize)]
pub struct Clipboard {
    operation: Operation,
    entries: Vec<PathBuf>,
    timestamp: SystemTime,
}

impl Clipboard {
    pub fn new(operation: Operation, entries: Vec<PathBuf>) -> Self {
        Self {
            operation,
            entries,
            timestamp: SystemTime::now(),
        }
    }

    pub fn operation(&self) -> &Operation {
        &self.operation
    }

    pub fn entries(&self) -> &[PathBuf] {
        &self.entries
    }

    pub fn get(&self, index: usize) -> Option<&PathBuf> {
        self.entries.get(index)
    }
}

/// Return the clipboard path and create its private cache directory if needed.
fn ensure_clipboard_dir() -> Result<PathBuf, YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    let parent = clipboard_file_path
        .parent()
        .ok_or_else(|| YoinkError::InvalidPath {
            path: clipboard_file_path.to_string_lossy().to_string(),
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
    let lock_path = ensure_clipboard_dir()?.with_extension("lock");
    let lock_file = owner_only_open_opts().create(true).open(&lock_path)?;
    lock_file.lock()?;
    Ok(lock_file)
}

pub fn save(clipboard: &Clipboard) -> Result<(), YoinkError> {
    let clipboard_file_path = ensure_clipboard_dir()?;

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
        // Remove the partial temp file when the save fails.
        let _ = fs::remove_file(&tmp_path);
    }
    Ok(write_result?)
}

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

pub fn clipboard_path() -> Result<PathBuf, YoinkError> {
    match cache_dir() {
        Some(path) => Ok(path.join("yoink").join("clipboard.json")),
        None => Err(YoinkError::CacheDirNotFound),
    }
}

pub fn clear() -> Result<(), YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    match fs::remove_file(clipboard_file_path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(YoinkError::Io(e)),
    }
}

/// Clear with the clipboard lock held. The CLI uses this directly.
/// paste already holds the lock, so it calls clear instead.
pub fn clear_locked() -> Result<(), YoinkError> {
    let _lock = lock_clipboard()?;
    clear()
}

pub fn stage(sources: Vec<PathBuf>, operation: Operation) {
    // Store absolute paths because paste may run from a different directory.
    let sources: Vec<PathBuf> = sources
        .into_iter()
        .map(|p| std::path::absolute(&p).unwrap_or(p))
        .collect();

    // Keep load, merge, and save under one lock.
    let _lock = match lock_clipboard() {
        Ok(lock) => lock,
        Err(e) => die(format!("locking clipboard: {}", e)),
    };
    let mut entries = match load() {
        Ok(existing) => {
            // Do not mix copy and cut entries. A copied file should not
            // become a move because a later command used yx.
            if !existing.entries().is_empty() && *existing.operation() != operation {
                let staged_label = match existing.operation() {
                    Operation::Copy => "copy",
                    Operation::Cut => "cut",
                };
                die(format!(
                    "clipboard already staged for {}; paste it or run 'yoink clear' first",
                    staged_label
                ));
            }
            existing.entries().to_vec()
        }
        Err(YoinkError::ClipboardEmpty) => vec![],
        Err(e) => die(format!("loading clipboard: {}", e)),
    };
    entries.extend(sources);
    let cb = Clipboard::new(operation, entries);
    let label = match cb.operation() {
        Operation::Copy => "copy",
        Operation::Cut => "cut",
    };
    match save(&cb) {
        Ok(()) => println!("Staged for {}", label),
        Err(e) => die(e),
    }
}

pub fn list() {
    match load() {
        Ok(cb) => {
            println!("Operation: {:?}", cb.operation());
            println!("{:<6} {}", "Index", "Path");
            for (index, entry) in cb.entries().iter().enumerate() {
                println!("  {:<4} {}", index, entry.display());
            }
        }
        Err(e) => die(e),
    }
}

pub fn paste(
    indexes: Vec<usize>,
    do_copy: &dyn Fn(&PathBuf, &PathBuf) -> bool,
    do_move: &dyn Fn(&PathBuf, &PathBuf) -> bool,
) {
    // Keep load, paste, and clipboard update under one lock.
    let _lock = match lock_clipboard() {
        Ok(lock) => lock,
        Err(e) => die(format!("locking clipboard: {}", e)),
    };
    match load() {
        Ok(cb) => {
            let current_dir = match std::env::current_dir() {
                Ok(dir) => dir,
                Err(e) => die(e),
            };

            let mut has_error = false;

            // Keep original indexes so cut paste removes only successful entries.
            let selected: Vec<(usize, &PathBuf)> = if indexes.is_empty() {
                cb.entries().iter().enumerate().collect()
            } else {
                let mut selected = Vec::new();
                for &i in &indexes {
                    match cb.get(i) {
                        Some(entry) => selected.push((i, entry)),
                        None => {
                            eprintln!("Error: index {} is out of range", i);
                            has_error = true;
                        }
                    }
                }
                selected
            };

            if selected.is_empty() {
                die("no valid indexes provided");
            }

            let mut pasted: Vec<usize> = Vec::new();
            for (index, entry) in &selected {
                let file_name = match entry.file_name() {
                    Some(name) => name,
                    None => {
                        eprintln!("Error: invalid path {}", entry.display());
                        has_error = true;
                        continue;
                    }
                };
                let dest = current_dir.join(file_name);
                let ok = match cb.operation() {
                    Operation::Copy => do_copy(entry, &dest),
                    Operation::Cut => do_move(entry, &dest),
                };
                if ok {
                    pasted.push(*index);
                } else {
                    has_error = true;
                }
            }

            // For cut, remove only entries that moved. Failed or skipped
            // entries stay staged.
            if matches!(cb.operation(), Operation::Cut) && !pasted.is_empty() {
                let remaining: Vec<PathBuf> = cb
                    .entries()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| !pasted.contains(i))
                    .map(|(_, entry)| entry.clone())
                    .collect();
                let update = if remaining.is_empty() {
                    clear()
                } else {
                    save(&Clipboard::new(Operation::Cut, remaining))
                };
                if let Err(e) = update {
                    eprintln!("Error: updating clipboard: {}", e);
                    has_error = true;
                }
            }

            if has_error {
                std::process::exit(1);
            }
        }
        Err(e) => die(e),
    }
}
