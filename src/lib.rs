pub mod cli;
pub mod clipboard;
pub mod error;
pub mod operations;
pub mod options;
pub mod platform;
pub mod util;

pub use error::YoinkError;
pub use operations::copy_op::{CopyOutcome, copy_path};
pub use operations::move_op::move_path;
pub use options::CopyOptions;
pub use platform::{FsInfo, FsProbe, create_probe};
