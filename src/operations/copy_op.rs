use std::path::Path;
use std::fs;
use std::io;
use thiserror::Error;


pub fn copy_file(source: &Path, dest: &Path) -> Result<u64, CopyError> {}
