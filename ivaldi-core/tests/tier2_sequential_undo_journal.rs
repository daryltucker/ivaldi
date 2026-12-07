//! Tier 2 Tests: Multi-Turn Sequential Edit Workflows
//!
//! **TRUTH**: Agents don't call `edit_files` (transaction). They call `edit_file` multiple times
//! in SEPARATE turns. Each call reads the CURRENT state of the file and modifies it.
//! This tests the REAL agent workflow.
//!
//! **BUG PATTERN**: Agent does edit → edit → edit → undo → files corrupted

use ivaldi_core::mutate::{EditFileArgs, EditFilesArgs, Mutator, WriteFileArgs};
use ivaldi_core::undo::{Journal, Undoer};
use std::fs;
use tempfile::TempDir;

/// Test: Three sequential edit_file calls (the REAL agent pattern)
/// Test: edit_file → undo → edit again (the "recovery loop" agents fall into)
#[tokio::test]
async fn test_edit_undo_recovery_loop() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let file = root.join("test.txt");

    // Create file
    let res = Mutator::write_file(
        root,
        WriteFileArgs {
            path: file.clone(),
            content: "original\n".to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    assert!(res.is_success());

    // Edit (this should work)
    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file.clone(),
            grep: Some("original".to_string()),
            replacement: "changed".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;

    // Undo
    Undoer::undo_last(root, &journal);

    // Edit AGAIN (this is where bugs often manifest)
    let result = Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file.clone(),
            grep: Some("original".to_string()),
            replacement: "changed again".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;

    assert!(
        result.is_success(),
        "Edit after undo failed: {:?}",
        result.error
    );
    assert!(fs::read_to_string(&file).unwrap().contains("changed again"));
}

/// Test: Verify journal entry counts match operations
#[tokio::test]
async fn test_journal_entries_match_operations() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join("journal.jsonl")).unwrap();
    let file = root.join("test.txt");

    // Create file
    Mutator::write_file(
        root,
        WriteFileArgs {
            path: file.clone(),
            content: "A\nB\nC\n".to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    // 3 edits
    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file.clone(),
            grep: Some("A".to_string()),
            replacement: "A'".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file.clone(),
            grep: Some("B".to_string()),
            replacement: "B'".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file.clone(),
            grep: Some("C".to_string()),
            replacement: "C'".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;

    // Journal should have 4 entries (1 write + 3 edits)
    let entries = journal.read_all().unwrap();
    assert_eq!(
        entries.len(),
        4,
        "Expected 4 journal entries, got {}",
        entries.len()
    );

    // Last entry should be the most recent edit
    let last_entry = entries.last().unwrap();
    assert_eq!(
        last_entry.action,
        ivaldi_core::undo::types::ActionType::Update
    );
}

/// Test: edit_files (transaction) vs sequential edit_file calls produce same result
#[tokio::test]
async fn test_transaction_vs_sequential_equivalence() {
    let temp = TempDir::new().unwrap();
    let root = temp.path();

    // File 1: Sequential calls
    let file1 = root.join("sequential.txt");
    let journal1 = Journal::open(root.join("journal1.jsonl")).unwrap();

    let res1 = Mutator::write_file(
        root,
        WriteFileArgs {
            path: file1.clone(),
            content: "A\nB\nC\n".to_string(),
            overwrite: true,
            append: false,
        },
        &journal1,
    );
    assert!(res1.is_success());

    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file1.clone(),
            grep: Some("A".to_string()),
            replacement: "A1".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal1,
    )
    .await;
    Mutator::edit_file(
        root,
        EditFileArgs {
            anchor: None,
            path: file1.clone(),
            grep: Some("B".to_string()),
            replacement: "B1".to_string(),
            query: None,
            section: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal1,
    )
    .await;

    // File 2: Transaction (same edits)
    let file2 = root.join("transaction.txt");
    let journal2 = Journal::open(root.join("journal2.jsonl")).unwrap();

    let res2 = Mutator::write_file(
        root,
        WriteFileArgs {
            path: file2.clone(),
            content: "A\nB\nC\n".to_string(),
            overwrite: true,
            append: false,
        },
        &journal2,
    );
    assert!(res2.is_success());

    Mutator::edit_files(
        root,
        EditFilesArgs {
            edits: vec![
                EditFileArgs {
                    anchor: None,
                    path: file2.clone(),
                    grep: Some("A".to_string()),
                    replacement: "A1".to_string(),
                    query: None,
                    section: None,
                    from_line: None,
                    to_line: None,
                    preview: false,
                },
                EditFileArgs {
                    anchor: None,
                    path: file2.clone(),
                    grep: Some("B".to_string()),
                    replacement: "B1".to_string(),
                    query: None,
                    section: None,
                    from_line: None,
                    to_line: None,
                    preview: false,
                },
            ],
        },
        &journal2,
    )
    .await;

    // Both should produce the same content
    let content1 = fs::read_to_string(&file1).unwrap();
    let content2 = fs::read_to_string(&file2).unwrap();
    assert_eq!(
        content1, content2,
        "Sequential and transaction should produce same result"
    );
}

/// Every journal entry names the tool and the
/// selector kind that produced it, so journal-based forensics is self-served.
#[tokio::test]
async fn test_journal_entries_carry_tool_and_selector() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("a.rs");
    let journal_path = dir.path().join("journal.jsonl");
    let journal = Journal::open(&journal_path).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: "fn a() {}\nfn b() {}\n".into(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    let r = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: path.clone(),
            replacement: "fn a() { 1 }".into(),
            query: Some(".functions[] | select(.name == \"a\")".into()),
            section: None,
            anchor: None,
            grep: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    let r = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: path.clone(),
            replacement: "fn b() { 2 }".into(),
            query: None,
            section: None,
            anchor: Some("fn b() {}".into()),
            grep: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    let lines: Vec<serde_json::Value> = std::fs::read_to_string(&journal_path)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert_eq!(lines[0]["tool"], "write_file");
    assert!(lines[0].get("selector").is_none());
    assert_eq!(lines[1]["tool"], "edit_file");
    assert_eq!(lines[1]["selector"], "query");
    assert_eq!(lines[2]["tool"], "edit_file");
    assert_eq!(lines[2]["selector"], "anchor");
}
