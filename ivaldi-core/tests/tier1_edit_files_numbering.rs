//! `edit_files` names the failing edit the way a person counts: the second
//! edit is "#2". Messages used the 0-based loop index, so a refusal of the
//! second edit said "edit #1" and sent the agent to fix the wrong one. (An
//! earlier "fix" only changed the punctuation around the number.)

use ivaldi_core::mutate::{EditFileArgs, EditFilesArgs, Mutator};
use ivaldi_core::undo::Journal;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn anchor_edit(path: &Path, anchor: &str, preview: bool) -> EditFileArgs {
    EditFileArgs {
        anchor: Some(anchor.to_string()),
        path: path.to_path_buf(),
        replacement: "X".to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview,
    }
}

/// Error message plus every advisory, as one string.
fn all_text(resp: &ivaldi_core::IvaldiResponse<Vec<std::path::PathBuf>>) -> String {
    let mut s = format!("{:?}", resp.error);
    for a in &resp.advisory {
        s.push_str(&a.content.to_string());
    }
    s
}

#[tokio::test]
async fn refusal_of_the_second_edit_says_two() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    fs::write(&a, "alpha\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![
                anchor_edit(&a, "alpha", false),
                anchor_edit(&a, "NOPE", false),
            ],
        },
        &journal,
    )
    .await;
    let text = all_text(&resp);
    assert!(text.contains("edit #2"), "{text}");
    assert!(!text.contains("edit #1"), "{text}");
}

#[tokio::test]
async fn unreadable_second_file_says_two() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    fs::write(&a, "alpha\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![
                anchor_edit(&a, "alpha", false),
                anchor_edit(&dir.path().join("missing.txt"), "x", false),
            ],
        },
        &journal,
    )
    .await;
    let text = all_text(&resp);
    assert!(text.contains("Edit #2"), "{text}");
}

#[tokio::test]
async fn mixed_preview_lists_one_based_numbers() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    fs::write(&a, "alpha beta\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![
                anchor_edit(&a, "alpha", false),
                anchor_edit(&a, "beta", true),
            ],
        },
        &journal,
    )
    .await;
    let text = all_text(&resp);
    assert!(text.contains("(#2)"), "{text}");
}
