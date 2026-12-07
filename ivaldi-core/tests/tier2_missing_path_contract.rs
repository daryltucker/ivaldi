//! Tier 2: a wrong input is refused, never answered with an empty success
//! (an empty result would be indistinguishable from a wrong query).
//!
//! **TRUTH**: `list_dir` and `find_files` on a path that does not exist are
//! `file_not_found` naming the path; `find_files` with a glob that does not
//! parse is `invalid_arg` quoting the glob error; `read_file` on a missing
//! file is `file_not_found` naming the path (not a bare "os error 2"), and
//! its truncation advisory names the MCP parameters, not CLI flags.

use ivaldi_core::list::{FsLister, ListDirArgs, Lister};
use ivaldi_core::navigate::{FindFilesArgs, FsNavigator, Navigator};
use ivaldi_core::observe::{FsObserver, Observer, ReadFileArgs};
use std::fs;
use tempfile::TempDir;

#[test]
fn list_dir_on_a_missing_directory_is_a_structured_error() {
    let dir = TempDir::new().unwrap();
    let ghost = dir.path().join("ghost");
    let r = FsLister::list_dir(ListDirArgs {
        path: ghost.clone(),
        sort: true,
        show_hidden: false,
        respect_agentignore: true,
        enable_gitignore: false,
    });
    assert!(
        r.is_error,
        "an empty list is not an answer: {:?}",
        r.content
    );
    let err = r.error.unwrap();
    assert_eq!(err.code, "file_not_found");
    assert!(err.message.contains("ghost"), "{}", err.message);
}

#[test]
fn list_dir_on_a_file_is_invalid_arg() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("f.txt");
    fs::write(&file, "x").unwrap();
    let r = FsLister::list_dir(ListDirArgs {
        path: file.clone(),
        sort: true,
        show_hidden: false,
        respect_agentignore: true,
        enable_gitignore: false,
    });
    assert!(r.is_error);
    let err = r.error.unwrap();
    assert_eq!(err.code, "invalid_arg");
    assert!(err.message.contains("f.txt"), "{}", err.message);
}

fn find(
    root: &std::path::Path,
    pattern: &str,
) -> ivaldi_core::IvaldiResponse<Vec<ivaldi_core::navigate::FileMatch>> {
    FsNavigator::find_files(FindFilesArgs {
        path: root.to_path_buf(),
        pattern: pattern.to_string(),
        max_depth: 5,
        max_entries: 100,
        timeout_ms: 2000,
        enable_gitignore: false,
        respect_agentignore: false,
    })
}

#[test]
fn find_files_on_a_missing_root_is_a_structured_error() {
    let dir = TempDir::new().unwrap();
    let r = find(&dir.path().join("nope"), "*.rs");
    assert!(r.is_error, "{:?}", r.content);
    let err = r.error.unwrap();
    assert_eq!(err.code, "file_not_found");
    assert!(err.message.contains("nope"), "{}", err.message);
}

#[test]
fn find_files_refuses_a_glob_that_does_not_parse() {
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("[weird].txt"), "x").unwrap();
    let r = find(dir.path(), "[");
    assert!(
        r.is_error,
        "a malformed glob must not fall back to substring matching: {:?}",
        r.content
    );
    let err = r.error.unwrap();
    assert_eq!(err.code, "invalid_arg");
    assert!(err.message.contains('['), "{}", err.message);
    // A valid glob still works.
    let ok = find(dir.path(), "*.txt");
    assert!(!ok.is_error);
    assert_eq!(ok.content.unwrap().len(), 1);
}

#[test]
fn read_file_missing_names_the_path() {
    let dir = TempDir::new().unwrap();
    let ghost = dir.path().join("missing.rs");
    let r = FsObserver::read_file(ReadFileArgs {
        path: ghost.clone(),
        ..Default::default()
    });
    assert!(r.is_error);
    let err = r.error.unwrap();
    assert_eq!(err.code, "file_not_found");
    assert!(
        err.message.contains("missing.rs"),
        "the error must name the file: {}",
        err.message
    );
}

#[test]
fn read_file_truncation_advisory_names_mcp_parameters() {
    let dir = TempDir::new().unwrap();
    let big = dir.path().join("big.txt");
    let body: String = (0..1200).map(|i| format!("line {i}\n")).collect();
    fs::write(&big, body).unwrap();
    let r = FsObserver::read_file(ReadFileArgs {
        path: big,
        ..Default::default()
    });
    assert!(!r.is_error);
    assert!(r.content.as_ref().unwrap().info.truncated);
    let msgs: Vec<String> = r.advisory.iter().map(|a| a.content.to_string()).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("from_line") && m.contains("to_line")),
        "{msgs:?}"
    );
    assert!(
        !msgs.iter().any(|m| m.contains("--from")),
        "CLI flags do not exist over MCP: {msgs:?}"
    );
}
