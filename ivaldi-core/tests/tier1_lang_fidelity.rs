//! Tier 1: Python/Go content fidelity
//!
//! **TRUTH**: vecq < v1.1.0 returned synthesized 14-byte stubs
//! (`def alpha(...)`) instead of real source spans for Python and Go.
//! v1.1.1 returns whole declarations. These tests pin that contract:
//! AST-scoped reads return verbatim source including the body, AST edits are
//! byte-exact, and rename_symbol works on both languages.

use ivaldi_core::mutate::{EditFileArgs, Mutator, RenameSymbolArgs, WriteFileArgs};
use ivaldi_core::observe::{FsObserver, Observer, ReadFileArgs};
use ivaldi_core::undo::Journal;
use std::fs;
use tempfile::tempdir;

const PY_SRC: &str = r#"def alpha(x):
    total = x + 1
    return total


def beta(y):
    return y * 2
"#;

const GO_SRC: &str = r#"package main

func Alpha(x int) int {
	total := x + 1
	return total
}

func Beta(y int) int {
	return y * 2
}
"#;

#[test]
fn test_python_query_read_returns_real_span() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mod.py");
    fs::write(&path, PY_SRC).unwrap();

    let result = FsObserver::read_file(ReadFileArgs {
        path: path.clone(),
        query: Some(".functions[] | select(.name == \"alpha\")".to_string()),
        section: None,
        ..Default::default()
    });
    assert!(!result.is_error, "{:?}", result.error);
    let content = result.content.unwrap().content;
    assert!(
        content.contains("total = x + 1"),
        "real body, not a 14-byte stub: {content}"
    );
    assert!(!content.contains("beta"), "scoped to alpha only: {content}");
}

#[test]
fn test_go_query_read_returns_real_span() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("main.go");
    fs::write(&path, GO_SRC).unwrap();

    let result = FsObserver::read_file(ReadFileArgs {
        path: path.clone(),
        query: Some(".functions[] | select(.name == \"Alpha\")".to_string()),
        section: None,
        ..Default::default()
    });
    assert!(!result.is_error, "{:?}", result.error);
    let content = result.content.unwrap().content;
    assert!(
        content.contains("total := x + 1"),
        "real body, not a stub: {content}"
    );
    assert!(!content.contains("Beta"), "scoped to Alpha only: {content}");
}

#[tokio::test]
async fn test_python_ast_edit_is_byte_exact() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mod.py");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: PY_SRC.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: path.clone(),
            replacement: "def alpha(x):\n    return x + 2".to_string(),
            query: Some(".functions[] | select(.name == \"alpha\")".to_string()),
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
    assert!(!response.is_error, "{:?}", response.error);
    let expected = "def alpha(x):\n    return x + 2\n\n\ndef beta(y):\n    return y * 2\n";
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
}

#[tokio::test]
async fn test_go_ast_edit_is_byte_exact() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("main.go");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: GO_SRC.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: path.clone(),
            replacement: "func Alpha(x int) int {\n\treturn x + 2\n}".to_string(),
            query: Some(".functions[] | select(.name == \"Alpha\")".to_string()),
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
    assert!(!response.is_error, "{:?}", response.error);
    let expected = "package main\n\nfunc Alpha(x int) int {\n\treturn x + 2\n}\n\nfunc Beta(y int) int {\n\treturn y * 2\n}\n";
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
}

#[tokio::test]
async fn test_python_rename_symbol() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("mod.py");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: PY_SRC.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::rename_symbol(
        dir.path(),
        RenameSymbolArgs {
            path: path.to_string_lossy().to_string(),
            old_name: "alpha".to_string(),
            new_name: "gamma".to_string(),
            symbol_type: Some("function".to_string()),
            scope: Some(ivaldi_core::mutate::RenameScope::File),
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("def gamma(x):"), "{content}");
    assert!(!content.contains("def alpha"), "{content}");
    assert!(content.contains("def beta"), "beta untouched: {content}");
}

#[tokio::test]
async fn test_go_rename_symbol() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("main.go");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: GO_SRC.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::rename_symbol(
        dir.path(),
        RenameSymbolArgs {
            path: path.to_string_lossy().to_string(),
            old_name: "Alpha".to_string(),
            new_name: "Gamma".to_string(),
            symbol_type: Some("function".to_string()),
            scope: Some(ivaldi_core::mutate::RenameScope::File),
        },
        &journal,
    )
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    assert!(content.contains("func Gamma(x int) int"), "{content}");
    assert!(!content.contains("func Alpha"), "{content}");
    assert!(content.contains("func Beta"), "Beta untouched: {content}");
}

/// JSON spans are surgical: a one-value change via edit_file --query touches
/// only the target line. This is the gate that retired edit_json.
#[tokio::test]
async fn test_json_query_edit_is_surgical() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("config.json");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let original = "{\n  \"name\": \"demo\",\n  \"version\": \"1.0.0\",\n  \"nested\": {\n    \"value\": 42\n  }\n}\n";
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: original.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );

    let response = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: path.clone(),
            replacement: "\"version\": \"1.1.0\",".to_string(),
            query: Some(".pairs[] | select(.name == \"version\")".to_string()),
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
    assert!(!response.is_error, "{:?}", response.error);
    let content = fs::read_to_string(&path).unwrap();
    let expected = "{\n  \"name\": \"demo\",\n  \"version\": \"1.1.0\",\n  \"nested\": {\n    \"value\": 42\n  }\n}\n";
    assert_eq!(
        content, expected,
        "only the version line changed; no whole-document rewrite"
    );
}
