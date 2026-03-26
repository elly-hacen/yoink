use crate::YoinkError;
use dirs::cache_dir;
use serde::{Deserialize, Serialize};
use serde_json::{from_str, to_string};
use std::time::SystemTime;
use std::{fs, path::PathBuf};

#[derive(Serialize, Deserialize, Debug)]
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

pub fn save(clipboard: &Clipboard) -> Result<(), YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    let parent = clipboard_file_path.parent().unwrap();
    if !parent.exists() {
        fs::create_dir_all(parent)?;
    }

    let json = to_string(clipboard)?;
    let tmp_path = clipboard_file_path.with_extension("json.tmp");
    fs::write(&tmp_path, json)?;
    fs::rename(&tmp_path, &clipboard_file_path)?;

    Ok(())
}

pub fn load() -> Result<Clipboard, YoinkError> {
    let clipboard_file_path = clipboard_path()?;
    let contents = match fs::read_to_string(clipboard_file_path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(YoinkError::ClipboardEmpty);
        }
        Err(e) => return Err(YoinkError::Io(e)),
    };

    let clipboard = from_str(&contents)?;
    Ok(clipboard)
}

pub fn clipboard_path() -> Result<PathBuf, YoinkError> {
    match cache_dir() {
        Some(path) => Ok(path.join("yoink").join("clipboard.json")),
        None => Err(YoinkError::InvalidPath {
            path: "cache directory not found".to_string(),
        }),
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

pub fn stage(sources: Vec<PathBuf>, operation: Operation) {
    let mut entries = match load() {
        Ok(existing) => existing.entries().to_vec(),
        Err(YoinkError::ClipboardEmpty) => vec![],
        Err(e) => {
            eprintln!("Error loading clipboard: {}", e);
            std::process::exit(1);
        }
    };
    entries.extend(sources);
    let cb = Clipboard::new(operation, entries);
    let label = match cb.operation() {
        Operation::Copy => "copy",
        Operation::Cut => "cut",
    };
    match save(&cb) {
        Ok(()) => println!("Staged for {}", label),
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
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
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}

pub fn paste(
    indexes: Vec<usize>,
    do_copy: &dyn Fn(&PathBuf, &PathBuf) -> bool,
    do_move: &dyn Fn(&PathBuf, &PathBuf) -> bool,
) {
    match load() {
        Ok(cb) => {
            let current_dir = match std::env::current_dir() {
                Ok(dir) => dir,
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            };

            let entries_to_paste: Vec<&PathBuf> = if indexes.is_empty() {
                cb.entries().iter().collect()
            } else {
                indexes.iter().filter_map(|&i| cb.get(i)).collect()
            };

            if entries_to_paste.is_empty() {
                eprintln!("Error: no valid indexes provided");
                std::process::exit(1);
            }

            let mut has_error = false;
            for entry in &entries_to_paste {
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
                if !ok {
                    has_error = true;
                }
            }

            if matches!(cb.operation(), Operation::Cut) && indexes.is_empty() {
                let _ = clear();
            }
            if has_error {
                std::process::exit(1);
            }
        }
        Err(e) => {
            eprintln!("Error: {}", e);
            std::process::exit(1);
        }
    }
}
