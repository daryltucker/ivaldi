//! Tier 1 Tests: Anchor selector — exact text match, uniqueness enforced
//!
//! **TRUTH**: a literal anchor must match exactly once; refusals carry the
//! match lines and context; edits are journaled and undoable.

use ivaldi_core::mutate::{EditFileArgs, Mutator, WriteFileArgs};
use ivaldi_core::undo::Journal;

use std::fs;
use tempfile::tempdir;

/// Anchor selector end-to-end: unique multi-line anchor replaces exactly
/// once, is journaled, and undo restores the original — exact text match,
/// uniqueness enforced.
#[tokio::test]
async fn test_anchor_selector_edit_and_undo() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("anchored.rs");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let original = "fn keep() {}\n\nfn target() {\n    old_line_a();\n    old_line_b();\n}\n";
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

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: file.clone(),
            replacement: "    new_line();".to_string(),
            query: None,
            section: None,
            anchor: Some("    old_line_a();\n    old_line_b();".to_string()),
            grep: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "fn keep() {}\n\nfn target() {\n    new_line();\n}\n"
    );

    // Undo restores byte-exact original
    let undo = ivaldi_core::undo::Undoer::undo_last(dir.path(), &journal);
    assert!(!undo.is_error, "{:?}", undo.error);
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

/// Ambiguous anchor refuses with each match's line number.
#[tokio::test]
async fn test_anchor_ambiguous_returns_error_with_lines() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("ambig.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let original = "dup()\nmid\ndup()\n";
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

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: file.clone(),
            replacement: "x".to_string(),
            query: None,
            section: None,
            anchor: Some("dup()".to_string()),
            grep: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(response.is_error, "ambiguous anchor must refuse");
    let advisory_text = format!("{:?}", response.advisory);
    assert!(
        advisory_text.contains('1') && advisory_text.contains('3'),
        "lists both match lines: {advisory_text}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

/// Providing two selectors at once is refused (exactly one required).
#[tokio::test]
async fn test_multiple_selectors_refused() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("multi.txt");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(&file, "content\n").unwrap();

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: file.clone(),
            replacement: "x".to_string(),
            query: None,
            section: None,
            anchor: Some("content".to_string()),
            grep: Some("content".to_string()),
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(response.is_error, "two selectors must be refused");
    assert!(format!("{:?}", response.error).contains("exactly ONE"));
}

fn anchor_args(file: &std::path::Path, anchor: &str) -> EditFileArgs {
    EditFileArgs {
        path: file.to_path_buf(),
        replacement: "x".to_string(),
        query: None,
        section: None,
        anchor: Some(anchor.to_string()),
        grep: None,
        from_line: None,
        to_line: None,
        preview: false,
    }
}

fn refusal(response: &ivaldi_core::IvaldiResponse<impl serde::Serialize>) -> serde_json::Value {
    assert!(response.is_error, "expected a refusal");
    response
        .advisory
        .iter()
        .map(|a| a.content.clone())
        .find(|c| c.get("selector_type").is_some())
        .expect("anchor refusal advisory")
}

/// Live use refused a whitespace-only miss with `"file_type": "text"` for a
/// `.rs` file and no hint that indentation was the only difference. Matching
/// stays exact; the refusal says what it found.
#[tokio::test]
async fn an_anchor_that_misses_only_on_indentation_says_so() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("nested.rs");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(
        &file,
        "impl C {\n    fn bump(&mut self) {\n        if self.n < 9 {\n            self.n += 1;\n        }\n    }\n}\n",
    )
    .unwrap();

    let r = Mutator::edit_file(
        dir.path(),
        anchor_args(&file, "if self.n < 9 {\n        self.n += 1;\n    }"),
        &journal,
    )
    .await;
    let c = refusal(&r);
    assert_eq!(c["file"]["file_type"], "Rust", "{c}");
    assert_eq!(c["whitespace_only"], true, "{c}");
    assert_eq!(c["closest_line"], 3, "{c}");
    assert_eq!(
        fs::read_to_string(&file).unwrap().matches("+= 1").count(),
        1
    );

    // A real miss is not called whitespace-only.
    let r = Mutator::edit_file(
        dir.path(),
        anchor_args(
            &file,
            "if self.n < 10 {\n            self.n += 1;\n        }",
        ),
        &journal,
    )
    .await;
    let c = refusal(&r);
    assert!(c.get("whitespace_only").is_none_or(|v| v == false), "{c}");
}
