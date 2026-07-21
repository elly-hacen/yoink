//! Linux probe: CoW via reflink ioctls (Phase A, not yet implemented).

use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, YoinkError};
use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

pub struct LinuxProbe {
    cow_cache: RwLock<HashMap<u64, CowError>>,
}

impl LinuxProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RwLock::new(HashMap::new()),
        }
    }
}

impl FsProbe for LinuxProbe {
    fn fs_info(&self, _path: &Path) -> Result<FsInfo, YoinkError> {
        todo!("Linux fs_info — Phase A")
    }

    fn try_cow_clone(&self, _src: &Path, _dest: &Path) -> CowResult {
        todo!("Linux try_cow_clone — Phase A")
    }
}
