use crate::YoinkError;
use nix::libc::{c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::{ffi::CString, io};

/*
// Standard macOS flags for clonefile
const CLONE_NOFOLLOW: u32 = 0x0001; // When user copies a symlink and wants the link, not the target file
const CLONE_NOOWNERCOPY: u32 = 0x0002; // When copying files from another user (e.g., sudo context), keep current user as owner
const CLONE_ACL: u32 = 0x0004; // Preserve exact permissions when copying between locations
*/

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    unsafe fn clonefile(src: *const c_char, dest: *const c_char, flags: u32) -> c_int;
}

pub fn clone_file(src: &Path, dst: &Path) -> Result<(), YoinkError> {
    let c_src = CString::new(src.as_os_str().as_bytes()).map_err(|_| YoinkError::InvalidPath {
        path: src.to_string_lossy().into_owned(),
    })?;

    let c_dst = CString::new(dst.as_os_str().as_bytes()).map_err(|_| YoinkError::InvalidPath {
        path: dst.to_string_lossy().into_owned(),
    })?;

    let result = unsafe { clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0) };

    // check result: 0 = success, -1 = failure
    if result == 0 {
        Ok(())
    } else {
        let err = io::Error::last_os_error();
        Err(YoinkError::CloneFileFailed {
            src: src.to_path_buf(),
            dest: dst.to_path_buf(),
            errno: err.raw_os_error().unwrap_or(-1),
        })
    }
}
