use std::fs;
use std::io;
use std::path::Path;
use thiserror::Error;

use yoink::operations::copy_op;
use yoink::copy_file;


fn main() {

    let src = Path::new("test.txt");
    // println!("{:?}", src);
    let dest = Path::new("dest.txt");

    match copy_file(src, dest) {
        Ok(bytes) => println!("Copied {} bytes", bytes),
        Err(e) => eprintln!("Error: {}", e),
    }
}
