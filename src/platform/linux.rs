use super::{FsInfo, FsProbe};
use crate::error::{CowError, CowResult, YoinkError};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

pub struct LinuxProbe {
    cow_cache: RefCell<HashMap<u64, CowError>>,
}

impl LinuxProbe {
    pub fn new() -> Self {
        Self {
            cow_cache: RefCell::new(HashMap::new()),
        }
    }
}

impl FsProbe for LinuxProbe {
    fn detect(&self, _path: &Path) -> Result<FsInfo, YoinkError> {
        todo!("Linux detect — Phase A")
    }

    fn cow_attempt(&self, _src: &Path, _dest: &Path) -> CowResult {
        todo!("Linux cow_attempt — Phase A")
    }
}
