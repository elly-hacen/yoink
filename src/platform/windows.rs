use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, YoinkError};
use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

pub struct WindowsProbe {
    cow_cache: RwLock<HashMap<u64, CowError>>,
}

impl WindowsProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RwLock::new(HashMap::new()),
        }
    }
}

impl FsProbe for WindowsProbe {
    fn detect(&self, _path: &Path) -> Result<FsInfo, YoinkError> {
        todo!("Windows detect")
    }

    fn cow_attempt(&self, _src: &Path, _dest: &Path) -> CowResult {
        todo!("Windows cow_attempt")
    }
}
