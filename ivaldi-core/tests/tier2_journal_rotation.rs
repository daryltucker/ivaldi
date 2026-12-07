//! Tier 2: the journal and its backups are bounded (the operator's rule:
//! keep the most recent ~100 operations, by count not age).
//!
//! **TRUTH**: after many more writes than the cap, the journal holds the
//! newest `IVALDI_JOURNAL_KEEP` entries (default 100), every backup still
//! referenced by a surviving entry is kept, every orphan is pruned, and
//! `undo` still restores the newest write. A command event (`exec`) is
//! skipped by undo like it was not there.

use ivaldi_core::mutate::{Mutator, WriteFileArgs};
use ivaldi_core::undo::types::{ActionType, JournalEntry};
use ivaldi_core::undo::{Journal, Undoer};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn write(root: &Path, journal: &Journal, name: &str, content: &str) {
    let path = root.join(name);
    let overwrite = path.exists();
    let r = Mutator::write_file(
        root,
        WriteFileArgs {
            path,
            content: content.to_string(),
            overwrite,
            append: false,
        },
        journal,
    );
    assert!(!r.is_error, "{name}: {:?}", r.error);
}

#[test]
fn the_journal_keeps_the_newest_entries_and_prunes_orphan_backups() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    // 160 updates of 160 distinct files: each takes one backup.
    for i in 0..160 {
        let name = format!("f{i}.txt");
        fs::write(root.join(&name), format!("v0 {i}\n")).unwrap();
        write(root, &journal, &name, &format!("v1 {i}\n"));
    }
    let entries = journal.read_all().unwrap();
    // Rotation is amortised: between rotations the file holds between
    // `keep` and `keep + slack(keep)` entries, never more.
    let keep = Journal::DEFAULT_KEEP;
    let slack = ivaldi_core::undo::rotation::slack(keep);
    assert!(
        (keep..=keep + slack).contains(&entries.len()),
        "bounded by count: {} entries, cap {keep} + slack {slack}",
        entries.len()
    );
    let oldest_kept = format!("f{}.txt", 160 - entries.len());
    assert!(
        entries[0].path.ends_with(&oldest_kept)
            && entries.last().unwrap().path.ends_with("f159.txt"),
        "the newest survive, oldest first: {:?} .. {:?}",
        entries[0].path,
        entries.last().unwrap().path
    );
    let referenced: HashSet<_> = entries
        .iter()
        .filter_map(|e| e.backup_ref.clone())
        .map(|p| p.file_name().unwrap().to_string_lossy().to_string())
        .collect();
    let on_disk: HashSet<_> = fs::read_dir(root.join(".ivaldi/backups"))
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(on_disk, referenced, "only referenced backups remain");
    assert_eq!(
        referenced.len(),
        entries.len(),
        "one backup per surviving update"
    );

    let u = Undoer::undo_last(root, &journal);
    assert!(u.content.unwrap().restored);
    assert_eq!(
        fs::read_to_string(root.join("f159.txt")).unwrap(),
        "v0 159\n"
    );
}

#[test]
fn the_cap_is_configurable() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let journal = Journal::for_project_with_keep(root, 5).unwrap();
    for i in 0..30 {
        write(root, &journal, &format!("g{i}.txt"), "x\n");
    }
    let n = journal.read_all().unwrap().len();
    assert!(
        (5..=5 + ivaldi_core::undo::rotation::slack(5)).contains(&n),
        "{n}"
    );
}

#[test]
fn a_command_event_is_not_undoable_and_does_not_block_undo() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::write(root.join("a.txt"), "one\n").unwrap();
    write(root, &journal, "a.txt", "two\n");
    let mut exec = JournalEntry::new(ActionType::Exec, root.to_path_buf());
    exec.tool = Some("run_command".into());
    exec.params = Some(serde_json::json!({"command": "true", "args": []}));
    journal.append(&exec).unwrap();

    let u = Undoer::undo_last(root, &journal);
    assert!(!u.is_error, "{:?}", u.error);
    assert!(
        u.content.unwrap().restored,
        "the exec event is skipped, the write is undone"
    );
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "one\n");

    let u = Undoer::undo_last(root, &journal);
    assert!(u.is_error, "nothing undoable is left: {:?}", u.content);
}
