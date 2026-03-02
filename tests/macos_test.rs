// use std::fs;
// use tempfile::TempDir;
// use yoink::YoinkError;
// use yoink::macos::clone_file;

// #[test]
// fn clone_file_success() {
//     let dir = TempDir::new().unwrap();
//     let src = dir.path().join("original.txt");
//     let dst = dir.path().join("cloned.txt");
//     fs::write(&src, "clone me").unwrap();

//     clone_file(&src, &dst).unwrap();

//     assert_eq!(fs::read_to_string(&dst).unwrap(), "clone me");
// }

// #[test]
// fn clone_file_dest_exists_fails() {
//     let dir = TempDir::new().unwrap();
//     let src = dir.path().join("source.txt");
//     let dst = dir.path().join("existing.txt");
//     fs::write(&src, "data").unwrap();
//     fs::write(&dst, "already here").unwrap();

//     let err = clone_file(&src, &dst).unwrap_err();
//     // errno 17 = EEXIST
//     assert!(matches!(err, YoinkError::CloneFileFailed { errno: 17, .. }));
// }

// #[test]
// fn clone_file_source_not_found() {
//     let dir = TempDir::new().unwrap();
//     let src = dir.path().join("ghost.txt");
//     let dst = dir.path().join("dest.txt");

//     let err = clone_file(&src, &dst).unwrap_err();
//     // errno 2 = ENOENT
//     assert!(matches!(err, YoinkError::CloneFileFailed { errno: 2, .. }));
// }

// #[test]
// fn clone_file_preserves_content() {
//     let dir = TempDir::new().unwrap();
//     let src = dir.path().join("data.bin");
//     let dst = dir.path().join("data_clone.bin");

//     let data: Vec<u8> = (0..=255).cycle().take(1024 * 100).collect();
//     fs::write(&src, &data).unwrap();

//     clone_file(&src, &dst).unwrap();

//     assert_eq!(fs::read(&dst).unwrap(), data);
// }

// #[test]
// fn clone_file_original_unchanged() {
//     let dir = TempDir::new().unwrap();
//     let src = dir.path().join("original.txt");
//     let dst = dir.path().join("clone.txt");
//     fs::write(&src, "don't touch me").unwrap();

//     clone_file(&src, &dst).unwrap();

//     // Source still intact
//     assert_eq!(fs::read_to_string(&src).unwrap(), "don't touch me");
// }
