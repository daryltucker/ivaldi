use ivaldi_core::mutate::{Mutator, WriteFileArgs};
use ivaldi_core::undo::{Journal, types::ActionType};
use std::fs;
use tempfile::TempDir;

#[test]
fn test_write_new_file() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();

    let target = root.join("new.txt");
    let args = WriteFileArgs {
        path: target.clone(),
        content: "Hello".to_string(),
        overwrite: false,
        append: false,
    };
    let result = Mutator::write_file(root, args, &journal);

    assert!(!result.is_error);
    assert_eq!(fs::read_to_string(&target).unwrap(), "Hello");

    let entries = journal.read_all().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, ActionType::Create);
    assert_eq!(entries[0].path, target);
}

#[test]
fn test_collision_failure_behavior() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();

    let target = root.join("exists.txt");
    fs::write(&target, "Old Content").unwrap();

    // Attempt write without overwrite flag -> Should FAIL
    let args = WriteFileArgs {
        path: target.clone(),
        content: "New Content".to_string(),
        overwrite: false,
        append: false,
    };
    let result = Mutator::write_file(root, args, &journal);

    assert!(result.is_error);
    match result.error {
        Some(e) => assert_eq!(e.code, "collision_error"),
        None => panic!("Expected collision_error"),
    }

    // Content should NOT be changed
    assert_eq!(fs::read_to_string(&target).unwrap(), "Old Content");
}

#[test]
fn test_overwrite_backup() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();

    let target = root.join("overwrite.txt");
    fs::write(&target, "Original").unwrap();

    // Write with overwrite=true
    let args = WriteFileArgs {
        path: target.clone(),
        content: "Modified".to_string(),
        overwrite: true,
        append: false,
    };
    let result = Mutator::write_file(root, args, &journal);

    assert!(!result.is_error);
    assert_eq!(fs::read_to_string(&target).unwrap(), "Modified");

    let entries = journal.read_all().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].action, ActionType::Update);
    assert!(entries[0].backup_ref.is_some());
    assert!(entries[0].checksum_before.is_some());

    // Verify backup exists
    let backup_path = entries[0].backup_ref.as_ref().unwrap();
    assert!(backup_path.exists());
    assert_eq!(fs::read_to_string(backup_path).unwrap(), "Original");
}

fn overwrite(root: &std::path::Path, path: std::path::PathBuf, content: &str, journal: &Journal) {
    let args = WriteFileArgs {
        path,
        content: content.to_string(),
        overwrite: true,
        append: false,
    };
    let result = Mutator::write_file(root, args, journal);
    assert!(!result.is_error, "{:?}", result.error);
}

/// The atomic write used to leave every file 0600 — so an edited script lost
/// `+x` and a shared config became owner-only.
#[cfg(unix)]
#[test]
fn an_overwrite_keeps_the_file_mode() {
    use std::os::unix::fs::PermissionsExt;
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let script = root.join("run.sh");
    fs::write(&script, "echo hi\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    overwrite(root, script.clone(), "echo hello\n", &journal);

    let mode = fs::metadata(&script).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o755, "mode after write: {mode:o}");
}

/// L-2: writing through a symlink used to replace the link with a regular
/// file and leave the file it pointed at untouched.
#[cfg(unix)]
#[test]
fn an_overwrite_through_a_symlink_edits_the_target_and_keeps_the_link() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let real = root.join("real.json");
    let link = root.join("link.json");
    fs::write(&real, "{}\n").unwrap();
    std::os::unix::fs::symlink("real.json", &link).unwrap();

    overwrite(root, link.clone(), "{\"a\": 1}\n", &journal);

    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&real).unwrap(), "{\"a\": 1}\n");
}

/// L-12: an identical write used to be journaled as an update (and backed up),
/// so the agent's next undo reverted nothing.
#[test]
fn an_identical_write_is_not_journaled() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let f = root.join("same.txt");
    fs::write(&f, "same\n").unwrap();

    let args = WriteFileArgs {
        path: f.clone(),
        content: "same\n".to_string(),
        overwrite: true,
        append: false,
    };
    let result = Mutator::write_file(root, args, &journal);

    assert!(!result.is_error);
    assert!(journal.read_all().unwrap().is_empty());
    assert!(
        result
            .advisory
            .iter()
            .any(|a| a.content.to_string().contains("\"unchanged\":true")),
        "{:?}",
        result.advisory
    );
}
