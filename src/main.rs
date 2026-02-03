use std::path::Path;
use yoink::copy_file;

fn main() {
    let src = Path::new("test.txt");
    let dest = Path::new("dest.txt");

    match copy_file(src, dest) {
        Ok(bytes) => println!("Copied {} bytes", bytes),
        Err(e) => eprintln!("Error: {}", e),
    }
}
