//! Tier 2: read_files answers in the order asked (a map
//! would lose the input order).
//!
//! **TRUTH**: `read_files` returns one entry per requested path, in the
//! order requested, each carrying the path and that file's own read result
//! (a missing file is an error entry, the others still read).

use ivaldi_core::observe::{FsObserver, Observer, ReadFilesArgs};
use std::fs;
use tempfile::TempDir;

#[test]
fn results_keep_input_order_and_carry_per_file_errors() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::write(root.join("c.txt"), "charlie\n").unwrap();
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    let paths = vec![
        root.join("c.txt"),
        root.join("ghost.txt"),
        root.join("a.txt"),
    ];
    let r = FsObserver::read_files(ReadFilesArgs {
        paths: paths.clone(),
    });
    assert!(!r.is_error, "one missing file does not fail the batch");
    let results = r.content.unwrap().results;
    let got: Vec<_> = results.iter().map(|e| e.path.clone()).collect();
    assert_eq!(got, paths, "order is the order asked");
    assert_eq!(
        results[0].result.content.as_ref().unwrap().content,
        "charlie\n"
    );
    assert!(results[1].result.is_error);
    assert_eq!(
        results[1].result.error.as_ref().unwrap().code,
        "file_not_found"
    );
    assert!(
        results[1]
            .result
            .error
            .as_ref()
            .unwrap()
            .message
            .contains("ghost.txt"),
        "per-file error names the file"
    );
    assert_eq!(
        results[2].result.content.as_ref().unwrap().content,
        "alpha\n"
    );

    // The wire shape: an array under `results`, in order.
    let json = serde_json::to_value(&results).unwrap();
    assert!(json.is_array());
    assert_eq!(json[1]["path"], serde_json::json!(root.join("ghost.txt")));
}
