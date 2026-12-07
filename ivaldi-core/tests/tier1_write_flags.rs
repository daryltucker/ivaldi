//! Tier 1: write_file's flags mean what the schema says.
//!
//! **TRUTH**: an existing file is never touched implicitly (collision
//! refusal), `append: true` adds to its end and is journaled with a backup,
//! `overwrite: true` replaces it, and both flags together are refused as a
//! contradiction — on a new file too — instead of silently appending.

use ivaldi_core::mutate::{Mutator, WriteFileArgs};
use ivaldi_core::undo::{Journal, types::ActionType};
use std::fs;
use tempfile::TempDir;

fn write(
    root: &std::path::Path,
    journal: &Journal,
    name: &str,
    content: &str,
    overwrite: bool,
    append: bool,
) -> ivaldi_core::IvaldiResponse<std::path::PathBuf> {
    Mutator::write_file(
        root,
        WriteFileArgs {
            path: root.join(name),
            content: content.to_string(),
            overwrite,
            append,
        },
        journal,
    )
}

#[test]
fn both_flags_are_refused_even_on_a_new_file() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let r = write(root, &journal, "new.txt", "x", true, true);
    assert!(
        r.is_error,
        "overwrite+append is a contradiction: {:?}",
        r.content
    );
    assert_eq!(r.error.as_ref().unwrap().code, "invalid_arg");
    assert!(!root.join("new.txt").exists(), "nothing written");
    assert!(journal.read_all().unwrap().is_empty(), "nothing journaled");

    fs::write(root.join("old.txt"), "old\n").unwrap();
    let r = write(root, &journal, "old.txt", "more\n", true, true);
    assert!(r.is_error);
    assert_eq!(r.error.as_ref().unwrap().code, "invalid_arg");
    assert_eq!(fs::read_to_string(root.join("old.txt")).unwrap(), "old\n");
}

#[test]
fn append_alone_appends_and_is_undoable() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    fs::write(root.join("log.txt"), "one\n").unwrap();
    let r = write(root, &journal, "log.txt", "two\n", false, true);
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(root.join("log.txt")).unwrap(),
        "one\ntwo\n"
    );
    let entries = journal.read_all().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, ActionType::Update);
    assert!(entries[0].backup_ref.is_some(), "a backup backs the undo");
}

#[test]
fn overwrite_alone_replaces() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    fs::write(root.join("cfg.txt"), "old\n").unwrap();
    let r = write(root, &journal, "cfg.txt", "new\n", true, false);
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(fs::read_to_string(root.join("cfg.txt")).unwrap(), "new\n");
}
