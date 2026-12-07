//! Tier 1: toggle_checkbox — content-matched Markdown task toggles.

use ivaldi_core::mutate::{CheckboxState, Mutator, ToggleCheckboxArgs, WriteFileArgs};
use ivaldi_core::undo::Journal;
use std::fs;
use tempfile::tempdir;

const MD: &str = "# Tasks\n\n- [ ] write docs\n- [x] ship code\n- [ ] tune perf\n";

async fn setup(dir: &tempfile::TempDir) -> (std::path::PathBuf, Journal) {
    let path = dir.path().join("todo.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: MD.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    (path, journal)
}

#[tokio::test]
async fn test_check_by_content() {
    let dir = tempdir().unwrap();
    let (path, journal) = setup(&dir).await;
    let response = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: path.clone(),
            pattern: "write docs".to_string(),
            state: CheckboxState::True,
            section: None,
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("- [x] write docs"), "{content}");
    assert!(
        content.contains("- [ ] tune perf"),
        "others untouched: {content}"
    );
}

#[tokio::test]
async fn test_toggle_flips_state() {
    let dir = tempdir().unwrap();
    let (path, journal) = setup(&dir).await;
    let response = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: path.clone(),
            pattern: "ship code".to_string(),
            state: CheckboxState::Toggle,
            section: None,
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("- [ ] ship code"), "{content}");
}

#[tokio::test]
async fn test_no_match_suggests_similar() {
    let dir = tempdir().unwrap();
    let (path, journal) = setup(&dir).await;
    let response = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: path.clone(),
            pattern: "wriet docs".to_string(),
            state: CheckboxState::True,
            section: None,
        },
        &journal,
    )
    .await;
    assert!(response.is_error, "typo pattern must refuse");
    let text = format!("{:?}{:?}", response.error, response.advisory);
    assert!(
        text.contains("write docs") || text.to_lowercase().contains("similar"),
        "suggests the real item: {text}"
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), MD);
}
