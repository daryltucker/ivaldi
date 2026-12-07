//! Tier 1: consumer-side fidelity gate for the vecq source-span contract —
//!
//! **TRUTH**: for every file type `edit_file --query` accepts and every
//! element vecq emits, the element's byte span reproduces the file's bytes,
//! `read_file --query` returns exactly that text, and a span edit touches
//! nothing outside the element — a Markdown item's neighbours stay
//! byte-identical — neighbours stay untouched — and a nested method keeps its
//! No `#[ignore]`, no per-language exemption.

use ivaldi_core::ast_edit::span::LineIndex;
use ivaldi_core::mutate::{EditFileArgs, Mutator, RenameSymbolArgs, WriteFileArgs};
use ivaldi_core::observe::vecq::{parse_with_spans, span_of, walk_elements};
use ivaldi_core::observe::{FsObserver, Observer, ReadFileArgs};
use ivaldi_core::undo::{Journal, Undoer};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use vecq::FileType;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/span")
}

/// Every fixture, in a stable order; the gate fails if the directory is empty.
fn fixture_files() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = fs::read_dir(fixtures())
        .expect("tests/fixtures/span exists")
        .map(|e| e.expect("dir entry").path())
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    assert!(files.len() >= 15, "fixture set shrank: {}", files.len());
    files
}

fn edit_args(path: &Path, query: &str, replacement: &str) -> EditFileArgs {
    EditFileArgs {
        path: path.to_path_buf(),
        replacement: replacement.to_string(),
        query: Some(query.to_string()),
        section: None,
        anchor: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview: false,
    }
}

fn sandbox_copy(dir: &tempfile::TempDir, name: &str) -> (PathBuf, Journal, String) {
    let src = fs::read_to_string(fixtures().join(name)).expect("fixture");
    let path = dir.path().join(name);
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: src.clone(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    (path, journal, src)
}

/// R1–R3 from the consumer's seat: every element of every file type has a
/// span, the span text IS `content`, the trivia sits exactly around it, and
/// the lines vecq reports are the lines the bytes are on.
#[tokio::test]
async fn every_element_span_reproduces_the_file_bytes() {
    for file in fixture_files() {
        let content = fs::read_to_string(&file).unwrap();
        let ftype = FileType::from_path(&file);
        assert_ne!(ftype, FileType::Unknown, "{}", file.display());
        let json = parse_with_spans(&content, ftype).await.unwrap();
        let index = LineIndex::new(&content);
        let mut seen = 0usize;
        walk_elements(&json, |key, element| {
            let label = format!("{}: .{key}[] {}", file.display(), element["name"]);
            let span = span_of(element).unwrap_or_else(|| panic!("{label}: no source span"));
            let text = &content[span.start..span.end];
            assert_eq!(
                element["content"].as_str().unwrap_or(""),
                text,
                "{label}: content != span text"
            );
            assert_eq!(
                &content[span.leading_start()..span.start],
                span.leading,
                "{label}: leading trivia"
            );
            assert_eq!(
                &content[span.end..span.trailing_end()],
                span.trailing,
                "{label}: trailing trivia"
            );
            let last = span.end.saturating_sub(1).max(span.start);
            assert_eq!(
                (index.line_of(span.start) as u64, index.line_of(last) as u64),
                (
                    element["line_start"].as_u64().unwrap(),
                    element["line_end"].as_u64().unwrap()
                ),
                "{label}: lines"
            );
            seen += 1;
        });
        assert!(seen > 0, "{}: no elements", file.display());
    }
}

/// `read_file --query` returns the span text of every element a category
/// selector reaches, for every file type — never `content` re-serialised,
/// never a trailing newline that is not in the file's bytes for that element.
#[tokio::test]
async fn read_query_returns_exactly_the_span_text_for_every_category() {
    for file in fixture_files() {
        let content = fs::read_to_string(&file).unwrap();
        let json = parse_with_spans(&content, FileType::from_path(&file))
            .await
            .unwrap();
        for (key, value) in json.as_object().unwrap() {
            let Some(items) = value.as_array() else {
                continue;
            };
            if items.is_empty() || !items[0].is_object() || items[0].get("source").is_none() {
                continue;
            }
            let expected: Vec<&str> = items
                .iter()
                .map(|e| {
                    let s = span_of(e).unwrap();
                    &content[s.start..s.end]
                })
                .collect();
            let result = FsObserver::read_file(ReadFileArgs {
                path: file.clone(),
                query: Some(format!(".{key}[]")),
                section: None,
                ..Default::default()
            });
            assert!(
                !result.is_error,
                "{}: .{key}[]: {:?}",
                file.display(),
                result.error
            );
            assert_eq!(
                result.content.unwrap().content,
                expected.join("\n\n---\n\n"),
                "{}: .{key}[]",
                file.display()
            );
        }
    }
}

/// Editing one Markdown list item leaves its neighbours and the paragraph
/// after the list byte-identical.
#[tokio::test]
async fn markdown_item_edit_touches_only_the_item() {
    let dir = tempdir().unwrap();
    let (path, journal, _) = sandbox_copy(&dir, "probe.md");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(&path, ".list_items[1]", "- [x] second item (done)"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "# Title\n\nIntro paragraph.\n\n## Tasks\n\n- [ ] first item\n- [x] second item (done)\n\nTrailing paragraph.\n"
    );
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(&path, ".headers[0]", "# New Title\n"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "# New Title\n\nIntro paragraph.\n\n## Tasks\n\n- [ ] first item\n- [x] second item (done)\n\nTrailing paragraph.\n"
    );
}

/// A method inside `impl` keeps its indentation: the span starts after the
/// indent, the agent writes the element exactly as read_file returned it.
#[tokio::test]
async fn nested_method_edit_keeps_indentation_byte_exact() {
    let dir = tempdir().unwrap();
    let (path, journal, _) = sandbox_copy(&dir, "nested.rs");
    let read = FsObserver::read_file(ReadFileArgs {
        path: path.clone(),
        query: Some(".functions[] | select(.name == \"m\")".into()),
        section: None,
        ..Default::default()
    });
    assert_eq!(
        read.content.unwrap().content,
        "pub fn m(&self) -> u8 {\n        1\n    }"
    );
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(
            &path,
            ".functions[] | select(.name == \"m\")",
            "pub fn m(&self) -> u8 {\n        9\n    }",
        ),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "struct S;\n\nimpl S {\n    /// doc m\n    pub fn m(&self) -> u8 {\n        9\n    }\n\n    pub fn n(&self) -> u8 {\n        2\n    }\n}\n"
    );
    let site = r
        .advisory
        .iter()
        .find(|a| a.content.to_string().contains("\"edited\""))
        .expect("edit site advisory");
    let site = site.content.to_string();
    assert!(
        site.contains("function m") && site.contains("\"column_start\":5"),
        "{site}"
    );
}

#[tokio::test]
async fn nested_python_method_edit_keeps_indentation_byte_exact() {
    let dir = tempdir().unwrap();
    let (path, journal, _) = sandbox_copy(&dir, "nested.py");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(
            &path,
            ".functions[] | select(.name == \"m\")",
            "def m(self):\n        return 9",
        ),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "class K:\n    \"\"\"K doc.\"\"\"\n\n    def m(self):\n        return 9\n\n    def n(self):\n        return 2\n"
    );
}

/// rename_symbol replaces inside the element's span only — nothing outside
#[tokio::test]
async fn rename_of_nested_method_keeps_indentation_and_siblings() {
    let dir = tempdir().unwrap();
    let (path, journal, src) = sandbox_copy(&dir, "nested.rs");
    let r = Mutator::rename_symbol(
        dir.path(),
        RenameSymbolArgs {
            path: path.to_string_lossy().to_string(),
            old_name: "m".into(),
            new_name: "renamed".into(),
            symbol_type: Some("function".into()),
            scope: None,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(r.content.unwrap().symbols_renamed, 1);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        src.replace("pub fn m(&self)", "pub fn renamed(&self)")
    );
}

/// An empty replacement deletes the element with the doc comment and
/// blank line it owns; nothing orphaned, nothing else touched.
#[tokio::test]
async fn delete_consumes_owned_trivia() {
    let dir = tempdir().unwrap();
    let (path, journal, _) = sandbox_copy(&dir, "probe.rs");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(&path, ".functions[] | select(.name == \"beta\")", ""),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "fn alpha() {\n    1\n}\n"
    );
    let diff = r.ui_diffs.join("\n");
    assert!(
        diff.contains("-/// doc for beta"),
        "diff shows the trivia going: {diff}"
    );
}

/// Journal/undo unchanged by span editing: whole-file snapshots restore.
#[tokio::test]
async fn undo_restores_a_span_edit() {
    let dir = tempdir().unwrap();
    let (path, journal, src) = sandbox_copy(&dir, "impl.rs");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(&path, ".functions[0]", "pub fn m(&self) -> u8 { 2 }"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_ne!(fs::read_to_string(&path).unwrap(), src);
    let undo = Undoer::undo_last(dir.path(), &journal);
    assert!(!undo.is_error, "{:?}", undo.error);
    assert_eq!(fs::read_to_string(&path).unwrap(), src);
}

/// JSON: the as-written pair is what gets replaced, no re-serialisation.
#[tokio::test]
async fn json_pair_edit_is_as_written() {
    let dir = tempdir().unwrap();
    let (path, journal, _) = sandbox_copy(&dir, "probe.json");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(&path, ".pairs[] | select(.name == \"a\")", "\"a\": 10"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "{\n  \"a\": 10,\n  \"b\": {\"c\": 2}\n}\n"
    );
}

/// TOML tables and YAML mappings have spans too (R3: no file type exempt).
#[tokio::test]
async fn toml_and_yaml_table_edits_are_byte_exact() {
    let dir = tempdir().unwrap();
    let (toml, journal, _) = sandbox_copy(&dir, "probe.toml");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(
            &toml,
            ".tables[] | select(.name == \"deps\")",
            "[deps]\ny = 2",
        ),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&toml).unwrap(),
        "[package]\nname = \"x\"\n\n[deps]\ny = 2\n"
    );
    let (yaml, journal, _) = sandbox_copy(&dir, "probe.yaml");
    let r = Mutator::edit_file(
        dir.path(),
        edit_args(
            &yaml,
            ".entries[] | select(.name == \"image\")",
            "image: redis",
        ),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&yaml).unwrap(),
        "services:\n  qdrant:\n    image: redis\n"
    );
}
