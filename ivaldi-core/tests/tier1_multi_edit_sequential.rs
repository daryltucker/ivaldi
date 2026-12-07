//! Tier 1 Tests: Multi-Editing — every selector resolved against the ORIGINAL
//!
//! **TRUTH**: edit_files resolves EVERY selector against the ORIGINAL file
//! content, then applies in one descending pass — an earlier edit can never
//! shift the addressing of a later one, a bad selector refuses the whole
//! batch before anything is written, and overlaps are a hard error.

use ivaldi_core::mutate::{EditFileArgs, EditFilesArgs, Mutator, WriteFileArgs};
use ivaldi_core::undo::Journal;

use std::fs;
use tempfile::tempdir;

#[tokio::test]
async fn test_edit_files_sequential_on_same_path() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("sequential.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    // 1. Setup original file
    let original = "line 1\nline 2\nline 3\n";
    let args = WriteFileArgs {
        path: file.clone(),
        content: original.to_string(),
        overwrite: true,
        append: false,
    };
    Mutator::write_file(dir.path(), args, &journal);

    // 2. Prepare two edits for the SAME file
    // Edit 1: change line 1
    let edit1 = EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: "REPLACED 1".to_string(),
        query: None,
        section: None,
        grep: Some("line 1".to_string()),
        from_line: None,
        to_line: None,
        preview: false,
    };
    // Edit 2: change line 2
    let edit2 = EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: "REPLACED 2".to_string(),
        query: None,
        section: None,
        grep: Some("line 2".to_string()),
        from_line: None,
        to_line: None,
        preview: false,
    };

    let multi_args = EditFilesArgs {
        edits: vec![edit1, edit2],
    };

    // 3. Execute Transaction
    let result = Mutator::edit_files(dir.path(), multi_args, &journal).await;

    // 4. VERIFY
    assert!(
        result.is_success(),
        "Transaction failed: {:?}",
        result.error
    );
    let final_content = fs::read_to_string(&file).unwrap();

    // Both lines should be replaced
    let expected = "REPLACED 1\nREPLACED 2\nline 3\n";
    assert_eq!(
        final_content, expected,
        "Edits were not applied sequentially!"
    );
}

/// The line-number trap: a growing first edit must NOT shift where the
/// second, line-addressed edit lands.
#[tokio::test]
async fn test_edit_files_line_numbers_resolve_against_original() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("lines.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let original = "l1\nl2\nl3\nl4\nl5\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: file.clone(),
            content: original.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    // Edit 1 grows line 2 into three lines; Edit 2 addresses line 4 by number.
    let grow = EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: "l2a\nl2b\nl2c".to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: Some(2),
        to_line: Some(2),
        preview: false,
    };
    let late = EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: "L4".to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: Some(4),
        to_line: Some(4),
        preview: false,
    };

    let result = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![grow, late],
        },
        &journal,
    )
    .await;
    assert!(result.is_success(), "{:?}", result.error);
    let content = fs::read_to_string(&file).unwrap();
    assert_eq!(
        content, "l1\nl2a\nl2b\nl2c\nl3\nL4\nl5\n",
        "line 4 must mean ORIGINAL line 4, not post-edit line 4"
    );
}

/// A bad selector anywhere in the batch refuses the whole batch —
/// zero bytes written, error names the failing edit index.
#[tokio::test]
async fn test_edit_files_bad_selector_refuses_whole_batch() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("atomic.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let original = "alpha\nbeta\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: file.clone(),
            content: original.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let good = EditFileArgs {
        anchor: Some("alpha".to_string()),
        path: file.clone(),
        replacement: "ALPHA".to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview: false,
    };
    let bad = EditFileArgs {
        anchor: Some("no such text anywhere".to_string()),
        path: file.clone(),
        replacement: "x".to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview: false,
    };

    let result = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![good, bad],
        },
        &journal,
    )
    .await;
    assert!(!result.is_success(), "batch must be refused");
    let advisory_text = format!("{:?}", result.advisory);
    // `bad` is the second edit, so "#2" (1-based). This asserted "#1" — it
    // had pinned the 0-based bug as the contract.
    assert!(
        advisory_text.contains("edit #2"),
        "error names the failing edit, counted from 1: {advisory_text}"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        original,
        "zero bytes written on refusal"
    );
}

/// Overlapping edits to the same region are contradictory instructions.
#[tokio::test]
async fn test_edit_files_overlap_is_hard_error() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("overlap.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let original = "l1\nl2\nl3\nl4\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: file.clone(),
            content: original.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let make_edit = |from: usize, to: usize, text: &str| EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: text.to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: Some(from),
        to_line: Some(to),
        preview: false,
    };

    let result = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![make_edit(1, 3, "x"), make_edit(3, 4, "y")],
        },
        &journal,
    )
    .await;
    assert!(!result.is_success(), "overlap must refuse");
    let err_text = format!("{:?}", result.error);
    assert!(err_text.contains("verlapping"), "{err_text}");
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[tokio::test]
async fn test_edit_files_rollback_preserves_initial_state() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("rollback.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    // 1. Setup original file
    let original = "initial\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: file.clone(),
            content: original.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    // 2. Edit 1: valid
    let edit1 = EditFileArgs {
        anchor: None,
        path: file.clone(),
        replacement: "modified\n".to_string(),
        query: None,
        section: None,
        grep: Some("initial".to_string()),
        from_line: None,
        to_line: None,
        preview: false,
    };

    // Edit 2: fails (path doesn't exist)
    let edit2 = EditFileArgs {
        anchor: None,
        path: dir.path().join("nonexistent.txt"),
        replacement: "fail".to_string(),
        query: None,
        section: None,
        grep: Some("any".to_string()),
        from_line: None,
        to_line: None,
        preview: false,
    };

    let result = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![edit1, edit2],
        },
        &journal,
    )
    .await;

    // 3. VERIFY
    assert!(!result.is_success(), "Transaction should have failed");
    let content = fs::read_to_string(&file).unwrap();
    assert_eq!(
        content, original,
        "File should have been rolled back to initial state"
    );
}
