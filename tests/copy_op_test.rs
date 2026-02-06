use std::fs;
use tempfile::TempDir;
use yoink::YoinkError;
use yoink::copy_file;

// Helper: create a temp dir with a source file
fn setup_test_file(content: &str) -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let src_path = dir.path().join("source.txt");
    fs::write(&src_path, content).unwrap();
    (dir, src_path)
}

#[test]
fn copy_file_success() {
    let (dir, src) = setup_test_file("hello yoink");
    let dest = dir.path().join("dest.txt");

    let bytes = copy_file(&src, &dest).unwrap();

    assert_eq!(bytes, 11);
    assert_eq!(fs::read_to_string(&dest).unwrap(), "hello yoink");
}

#[test]
fn copy_file_empty_file() {
    let (dir, src) = setup_test_file("");
    let dest = dir.path().join("dest.txt");

    let bytes = copy_file(&src, &dest).unwrap();

    assert_eq!(bytes, 0);
    assert!(dest.exists());
}

#[test]
fn copy_file_source_not_found() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("nonexistent.txt");
    let dest = dir.path().join("dest.txt");

    let err = copy_file(&src, &dest).unwrap_err();
    assert!(matches!(err, YoinkError::NotFound { .. }));
}

#[test]
fn copy_file_source_is_directory() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("subdir");
    fs::create_dir(&src).unwrap();
    let dest = dir.path().join("dest.txt");

    let err = copy_file(&src, &dest).unwrap_err();
    assert!(matches!(err, YoinkError::NotAFile { .. }));
}

#[test]
fn copy_file_dest_already_exists() {
    let (dir, src) = setup_test_file("original");
    let dest = dir.path().join("dest.txt");
    fs::write(&dest, "already here").unwrap();

    let err = copy_file(&src, &dest).unwrap_err();
    assert!(matches!(err, YoinkError::DestinationExists { .. }));
}

#[test]
fn copy_file_dest_parent_not_found() {
    let (dir, src) = setup_test_file("data");
    let dest = dir.path().join("no_such_dir").join("dest.txt");

    let err = copy_file(&src, &dest).unwrap_err();
    assert!(matches!(err, YoinkError::DestinationNotFound { .. }));
}

#[test]
fn copy_file_preserves_content() {
    let content = "line1\nline2\nline3\n";
    let (dir, src) = setup_test_file(content);
    let dest = dir.path().join("dest.txt");

    copy_file(&src, &dest).unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), content);
}

#[test]
fn copy_file_large_content() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("big.bin");
    let dest = dir.path().join("big_copy.bin");

    // Create a file larger than BUFFER_SIZE (64KB)
    let data: Vec<u8> = (0..=255).cycle().take(128 * 1024).collect();
    fs::write(&src, &data).unwrap();

    let bytes = copy_file(&src, &dest).unwrap();

    assert_eq!(bytes, 128 * 1024);
    assert_eq!(fs::read(&dest).unwrap(), data);
}

#[test]
fn copy_file_same_dir_different_name() {
    let (dir, src) = setup_test_file("same dir copy");
    let dest = dir.path().join("copy.txt");

    copy_file(&src, &dest).unwrap();

    assert_eq!(fs::read_to_string(&dest).unwrap(), "same dir copy");
    // Original still exists
    assert!(src.exists());
}
