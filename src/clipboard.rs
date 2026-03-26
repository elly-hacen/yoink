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
