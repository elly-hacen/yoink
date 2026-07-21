//! # yoink
//!
//! Smarter, faster `cp` and `mv` with CoW cloning and a file clipboard.
//!
//! One binary (`yoink`) with two symlink aliases: `yy` copies, `yx` moves.
//! The library layer exposes the copy and move engines ([`copy_path`],
//! [`move_path`]) plus the clipboard that backs the stage/paste workflow.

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
