//! Tier 1: append_to_section end-to-end (dispatch + markdown + json branches)

use ivaldi_core::mutate::{AppendToSectionArgs, InsertPosition, Mutator, WriteFileArgs};
use ivaldi_core::undo::Journal;
use std::fs;
use tempfile::tempdir;

const MD_SRC: &str = "# Title\n\n## Features\n- existing\n\n## Other\n- other item\n";

#[tokio::test]
async fn test_append_to_markdown_section_end() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("doc.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: MD_SRC.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: path.clone(),
            section: "## Features".into(),
            content: "- brand new".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("- brand new"), "{content}");
    // Inserted inside the Features section, before ## Other.
    let features_pos = content.find("- brand new").unwrap();
    let other_pos = content.find("## Other").unwrap();
    assert!(
        features_pos < other_pos,
        "appended inside Features, not after Other: {content}"
    );
}

#[tokio::test]
async fn test_append_to_missing_section_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("doc.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(&path, MD_SRC).unwrap();

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: path.clone(),
            section: "## Nonexistent".into(),
            content: "- x".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(response.is_error, "missing section must refuse");
    assert_eq!(fs::read_to_string(&path).unwrap(), MD_SRC);
}

#[tokio::test]
async fn test_append_to_json_points_at_edit_file() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("cfg.json");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(&path, "[1, 2]\n").unwrap();

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path,
            section: "root".into(),
            content: "3".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(
        response.is_error,
        "json branch is explicit about its limits"
    );
    let msg = format!("{:?}", response.error);
    assert!(
        msg.contains("edit_file"),
        "points at the surviving tool: {msg}"
    );
}

#[tokio::test]
async fn test_append_unsupported_file_type_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("data.xyz");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(&path, "opaque").unwrap();

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path,
            section: "any".into(),
            content: "x".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(response.is_error);
}

#[tokio::test]
async fn test_append_to_rust_struct_section() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("model.rs");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let src =
        "pub struct Config {\n    pub verbose: bool,\n    pub port: u16,\n}\n\npub fn other() {}\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: src.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: path.clone(),
            section: "Config".into(),
            content: "pub retries: u8,".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("pub retries: u8,"), "{content}");
    let field_pos = content.find("pub retries").unwrap();
    let brace_pos = content.find("}\n").unwrap();
    assert!(field_pos < brace_pos, "field inside the struct: {content}");
    assert!(content.contains("pub fn other()"), "neighbours intact");
}

#[tokio::test]
async fn test_append_to_missing_code_section_refused() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("model.rs");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(&path, "pub fn only() {}\n").unwrap();

    let response = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path,
            section: "Nothing".into(),
            content: "x".to_string(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(response.is_error);
}
