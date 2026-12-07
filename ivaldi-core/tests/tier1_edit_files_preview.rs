//! `edit_files` preview is a dry run.
//!
//! Every edit in a batch is an `EditFileArgs`, which carries `preview`, and
//! the served schema documents it ("returns diff without applying changes").
//! `edit_files` never read it: a batch with `preview: true` on every edit
//! wrote every file, journaled the writes, and answered with a path list and
//! diff blocks indistinguishable from a real preview.
//!
//! Contract pinned here:
//! - all edits `preview: true` → resolve and apply in memory, return the
//!   diffs, write nothing, journal nothing;
//! - mixed flags → refused before anything is written ("preview some, write
//!   others" has no meaning in an atomic batch);
//! - no `preview` → writes, as before.

use ivaldi_core::mutate::{EditFileArgs, EditFilesArgs, Mutator};
use ivaldi_core::undo::Journal;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

fn anchor_edit(path: &Path, anchor: &str, replacement: &str, preview: bool) -> EditFileArgs {
    EditFileArgs {
        anchor: Some(anchor.to_string()),
        path: path.to_path_buf(),
        replacement: replacement.to_string(),
        query: None,
        section: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview,
    }
}

fn journal_lines(dir: &Path) -> usize {
    fs::read_to_string(dir.join("journal.jsonl"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn all_preview_batch_writes_nothing_and_returns_diffs() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "VERSION 0.1.0\n").unwrap();
    fs::write(&b, "version = \"0.1.0\"\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![
                anchor_edit(&a, "0.1.0", "0.2.0", true),
                anchor_edit(&b, "0.1.0", "0.2.0", true),
            ],
        },
        &journal,
    )
    .await;

    assert!(!resp.is_error, "preview must succeed: {:?}", resp.error);
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        "VERSION 0.1.0\n",
        "a.txt was written"
    );
    assert_eq!(
        fs::read_to_string(&b).unwrap(),
        "version = \"0.1.0\"\n",
        "b.txt was written"
    );
    assert_eq!(
        journal_lines(dir.path()),
        0,
        "a preview must journal nothing"
    );
    assert_eq!(resp.ui_diffs.len(), 2, "one diff per file");
    assert!(
        resp.ui_diffs
            .iter()
            .all(|d| d.contains("+VERSION 0.2.0") || d.contains("+version = \"0.2.0\""))
    );
    assert!(
        resp.advisory
            .iter()
            .any(|a| a.content.to_string().contains("PREVIEW")),
        "the agent must be told nothing was written: {:?}",
        resp.advisory
    );
}

#[tokio::test]
async fn mixed_preview_flags_are_refused_and_nothing_is_written() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "alpha\n").unwrap();
    fs::write(&b, "beta\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![
                anchor_edit(&a, "alpha", "ALPHA", true),
                anchor_edit(&b, "beta", "BETA", false),
            ],
        },
        &journal,
    )
    .await;

    assert!(resp.is_error, "mixed preview flags must be refused");
    assert_eq!(fs::read_to_string(&a).unwrap(), "alpha\n");
    assert_eq!(fs::read_to_string(&b).unwrap(), "beta\n");
    assert_eq!(journal_lines(dir.path()), 0);
}

#[tokio::test]
async fn batch_without_preview_still_writes() {
    let dir = tempdir().unwrap();
    let a = dir.path().join("a.txt");
    fs::write(&a, "alpha\n").unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();

    let resp = Mutator::edit_files(
        dir.path(),
        EditFilesArgs {
            edits: vec![anchor_edit(&a, "alpha", "ALPHA", false)],
        },
        &journal,
    )
    .await;

    assert!(!resp.is_error, "{:?}", resp.error);
    assert_eq!(fs::read_to_string(&a).unwrap(), "ALPHA\n");
    assert_eq!(journal_lines(dir.path()), 1);
}
