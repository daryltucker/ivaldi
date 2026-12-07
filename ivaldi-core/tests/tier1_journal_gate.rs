//! Tier 1: the journal is an event log for every file write; the snapshot
//! copy is taken only for files git does not ignore (the operator's
//! design, 2026-12-06, replacing "off by default").
//!
//! **TRUTH**: writing a git-ignored file (`.env`) is journaled — tool,
//! parameters with content fields reduced to length+hash, checksums — but
//! no byte of it is copied into `.ivaldi/backups/`, and the response says
//! so; writing a file git does not ignore is journaled with its parameters
//! as sent and backed up with mode 0600. `undo` on the ignored write
//! consumes the entry without restoring (reported, not silent); `undo` on
//! the normal write restores. Without a repository nothing is ignored and
//! everything is snapshotted — the uncommitted-project case. `.ivaldi/`
//! carries its own `.gitignore` and 0700/0600 modes.

use ivaldi_core::mutate::{EditFileArgs, Mutator, WriteFileArgs};
use ivaldi_core::undo::types::{ActionType, Snapshot};
use ivaldi_core::undo::{Journal, Undoer};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tempfile::TempDir;

fn git_project() -> TempDir {
    let dir = TempDir::new().unwrap();
    git2::Repository::init(dir.path()).unwrap();
    fs::write(dir.path().join(".gitignore"), ".env\nsecrets/\n").unwrap();
    dir
}

fn write(root: &Path, journal: &Journal, rel: &str, content: &str, overwrite: bool) {
    let r = Mutator::write_file(
        root,
        WriteFileArgs {
            path: root.join(rel),
            content: content.to_string(),
            overwrite,
            append: false,
        },
        journal,
    );
    assert!(!r.is_error, "{rel}: {:?}", r.error);
}

fn backups(root: &Path) -> Vec<String> {
    fs::read_dir(root.join(".ivaldi/backups"))
        .map(|d| {
            d.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn an_ignored_file_is_journaled_but_never_copied() {
    let dir = git_project();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::write(root.join(".env"), "SECRET=old\n").unwrap();

    let r = Mutator::write_file(
        root,
        WriteFileArgs {
            path: root.join(".env"),
            content: "SECRET=new\n".to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(root.join(".env")).unwrap(),
        "SECRET=new\n"
    );
    assert!(
        backups(root).is_empty(),
        "no copy of an ignored file: {:?}",
        backups(root)
    );

    let entries = journal.read_all().unwrap();
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.action, ActionType::Update);
    assert!(e.backup_ref.is_none());
    assert!(
        matches!(e.snapshot, Snapshot::Skipped { .. }),
        "{:?}",
        e.snapshot
    );
    assert!(e.redacted, "parameters of an ignored write are hashed");
    let params = e.params.as_ref().expect("the event carries its parameters");
    assert_eq!(params["content"]["bytes"], 11);
    assert!(params["content"]["sha256"].is_string());
    assert!(
        !params.to_string().contains("SECRET"),
        "no secret text in the journal: {params}"
    );
    assert!(e.checksum_before.is_some() && e.checksum_after.is_some());
    assert!(
        format!("{:?}", r.advisory).contains("snapshot_skipped"),
        "the agent is told: {:?}",
        r.advisory
    );
}

#[test]
fn a_tracked_file_is_journaled_with_its_parameters_and_backed_up_0600() {
    let dir = git_project();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::write(root.join("app.rs"), "fn a() {}\n").unwrap();
    write(root, &journal, "app.rs", "fn b() {}\n", true);

    let copies = backups(root);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert_eq!(mode(&root.join(".ivaldi/backups").join(&copies[0])), 0o600);
    let e = &journal.read_all().unwrap()[0];
    assert_eq!(e.snapshot, Snapshot::Taken);
    assert!(!e.redacted);
    assert_eq!(e.params.as_ref().unwrap()["content"], "fn b() {}\n");
    assert_eq!(e.tool.as_deref(), Some("write_file"));
}

#[test]
fn undo_consumes_an_unsnapshotted_entry_without_touching_the_file() {
    let dir = git_project();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::write(root.join("app.rs"), "one\n").unwrap();
    write(root, &journal, "app.rs", "two\n", true);
    fs::write(root.join(".env"), "A=1\n").unwrap();
    write(root, &journal, ".env", "A=2\n", true);

    let u = Undoer::undo_last(root, &journal);
    assert!(!u.is_error, "{:?}", u.error);
    let result = u.content.unwrap();
    assert!(!result.restored);
    assert_eq!(result.reason.as_deref(), Some("not_snapshotted"));
    assert_eq!(
        fs::read_to_string(root.join(".env")).unwrap(),
        "A=2\n",
        "untouched"
    );
    assert!(format!("{:?}", u.advisory).contains("undo_not_restored"));

    let u = Undoer::undo_last(root, &journal);
    assert!(!u.is_error, "{:?}", u.error);
    assert!(u.content.unwrap().restored);
    assert_eq!(fs::read_to_string(root.join("app.rs")).unwrap(), "one\n");
}

#[test]
fn an_ignored_edit_hashes_its_anchor_and_replacement() {
    let dir = git_project();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::create_dir_all(root.join("secrets")).unwrap();
    fs::write(root.join("secrets/k.txt"), "token=abc\n").unwrap();
    let r = tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(Mutator::edit_file(
            root,
            EditFileArgs {
                path: root.join("secrets/k.txt"),
                replacement: "token=xyz".into(),
                query: None,
                section: None,
                anchor: Some("token=abc".into()),
                grep: None,
                from_line: None,
                to_line: None,
                preview: false,
            },
            &journal,
        ));
    assert!(!r.is_error, "{:?}", r.error);
    let e = &journal.read_all().unwrap()[0];
    assert!(e.redacted);
    let params = e.params.as_ref().unwrap();
    assert!(params["anchor"]["sha256"].is_string(), "{params}");
    assert!(params["replacement"]["sha256"].is_string(), "{params}");
    assert!(!params.to_string().contains("token="), "{params}");
    assert!(backups(root).is_empty());
}

#[test]
fn without_a_repository_everything_is_snapshotted() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    fs::write(root.join(".env"), "A=1\n").unwrap();
    write(root, &journal, ".env", "A=2\n", true);
    assert_eq!(
        backups(root).len(),
        1,
        "no git, no signal: the copy is kept"
    );
    let u = Undoer::undo_last(root, &journal);
    assert!(u.content.unwrap().restored);
    assert_eq!(fs::read_to_string(root.join(".env")).unwrap(), "A=1\n");
}

#[test]
fn the_state_dir_ignores_itself_and_is_private() {
    let dir = git_project();
    let root = dir.path();
    let journal = Journal::for_project(root).unwrap();
    write(root, &journal, "a.txt", "x\n", false);
    assert_eq!(
        fs::read_to_string(root.join(".ivaldi/.gitignore")).unwrap(),
        "*\n"
    );
    assert_eq!(mode(&root.join(".ivaldi")), 0o700);
    assert_eq!(mode(&root.join(".ivaldi/journal.jsonl")), 0o600);
    let repo = git2::Repository::open(root).unwrap();
    assert!(
        repo.is_path_ignored(".ivaldi/journal.jsonl").unwrap(),
        "git never sees the journal"
    );
}

#[test]
fn undo_refuses_to_restore_outside_the_project() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(&root).unwrap();
    let outside = dir.path().join("elsewhere.txt");
    fs::write(&outside, "keep\n").unwrap();
    let journal = Journal::for_project(&root).unwrap();
    // A journal line naming a path outside the project (a hand-edited or
    // relocated journal): consumed, reported, never restored.
    let mut entry =
        ivaldi_core::undo::types::JournalEntry::new(ActionType::Create, outside.clone());
    entry.checksum_after = None;
    journal.append(&entry).unwrap();
    let u = Undoer::undo_last(&root, &journal);
    assert!(!u.is_error, "{:?}", u.error);
    let result = u.content.unwrap();
    assert!(!result.restored);
    assert_eq!(result.reason.as_deref(), Some("outside_project"));
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep\n");
}
