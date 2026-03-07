pub mod clipboard;
pub mod error;
pub mod operations;
pub mod platform;

pub use error::YoinkError;
pub use operations::copy_op::copy_file;
pub use operations::move_op::move_file;
pub use platform::{FsInfo, FsProbe, create_probe};
