// `analyze_dir` `dir_count` must be the
// number of SUBDIRECTORIES below the analyzed root — the root itself is not
// counted: a tree with 2 subdirs reports 2 and an empty directory 0.
// These tests drive the same entry point the MCP tool dispatches to
// (`Analyzer::analyze_dir`) and assert exact counts on known fixtures.
use ivaldi_core::observe::analyze::{AnalyzeDirArgs, Analyzer};
use std::fs;
use tempfile::TempDir;

fn analyze(root: &std::path::Path, max_depth: usize) -> ivaldi_core::observe::analyze::DirAnalysis {
    let args = AnalyzeDirArgs {
        path: root.to_path_buf(),
        max_depth,
        respect_agentignore: false,
        with_ast: false,
        enable_usages: false,
    };
    let resp = Analyzer::analyze_dir(args);
    assert!(
        !resp.is_error,
        "analyze_dir should succeed: {:?}",
        resp.error
    );
    resp.content.unwrap()
}

#[test]
fn dir_count_excludes_root_counts_subdirs() {
    // Fixture: root + 3 subdirs (one nested) + 2 files at root level.
    // True subdir count below root: sub_a, sub_b, sub_a/deep => 3.
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("sub_a/deep")).unwrap();
    fs::create_dir_all(root.join("sub_b")).unwrap();
    fs::write(root.join("one.txt"), "1").unwrap();
    fs::write(root.join("two.txt"), "2").unwrap();
    fs::write(root.join("sub_a/in_a.rs"), "fn a() {}").unwrap();

    let analysis = analyze(root, 5);
    assert_eq!(
        analysis.dir_count, 3,
        "dir_count must count subdirs below root (sub_a, sub_b, sub_a/deep), root excluded"
    );
    assert_eq!(
        analysis.file_count, 3,
        "file_count unchanged by the dir_count rule"
    );
}

#[test]
fn dir_count_zero_for_empty_dir() {
    // The 0-subdir edge: an empty directory must report dir_count=0 —
    // not 1 (the pre-fix root increment) and not any underflow.
    let dir = TempDir::new().unwrap();
    let analysis = analyze(dir.path(), 5);
    assert_eq!(
        analysis.dir_count, 0,
        "empty dir must report dir_count=0(root is not counted)"
    );
    assert_eq!(analysis.file_count, 0);
}

#[test]
fn dir_count_respects_max_depth() {
    // max_depth=1 visits only direct children: sub_a is counted, its nested
    // subdir sub_a/deep is not visited and therefore not counted. This pins
    // the walker-skip semantics the count relies on (count == what the
    // walk saw, minus the root).
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("sub_a/sub_b")).unwrap();
    fs::write(root.join("sub_a/file.txt"), "x").unwrap();

    let analysis = analyze(root, 1);
    assert_eq!(
        analysis.dir_count, 1,
        "max_depth=1 counts only direct subdirs (sub_a), not sub_a/sub_b"
    );
}
