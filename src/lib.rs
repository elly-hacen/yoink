pub mod error;
pub mod clipboard;
pub mod operations;
pub mod macos;

pub use error::CopyError;
pub use operations::copy_op::copy_file;