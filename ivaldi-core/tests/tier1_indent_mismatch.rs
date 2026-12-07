//! Tier 1: `indent_mismatch` — insight, never an adjustment: a `query` edit
//! is written exactly as sent. When the replacement for a nested element has
//! continuation lines indented less than the element it replaces (a "naked"
//! body), the agent gets a Warning naming it — in Rust, where the file still
//! parses and nothing else would say so, and in Python. The symmetric
//! write-back (what `read_file --query` returned) never warns.
//!
//! **TRUTH**: a `query` edit is written exactly as sent. When the replacement
//! for a nested element has continuation lines indented less than the element
//! it replaces (a "naked" body), the agent gets a Warning naming it — in Rust,
//! where the file still parses and nothing else would say so, and in Python.
//! The symmetric write-back (what `read_file --query` returned) never warns.

use ivaldi_core::advisory::AdvisoryLevel;
use ivaldi_core::mutate::{EditFileArgs, Mutator};
use ivaldi_core::undo::Journal;
use std::fs;
use std::path::Path;
use tempfile::tempdir;

const RUST: &str = "struct S;\n\nimpl S {\n    pub fn m(&self) -> u8 {\n        1\n    }\n}\n";
const PY: &str = "class K:\n    def m(self):\n        return 1\n";

fn query_edit(path: &Path, name: &str, replacement: &str) -> EditFileArgs {
    EditFileArgs {
        path: path.to_path_buf(),
        replacement: replacement.to_string(),
        query: Some(format!(".functions[] | select(.name == \"{name}\")")),
        section: None,
        anchor: None,
        grep: None,
        from_line: None,
        to_line: None,
        preview: false,
    }
}

async fn edit(
    file: &str,
    src: &str,
    replacement: &str,
) -> (String, Vec<(AdvisoryLevel, serde_json::Value)>) {
    let dir = tempdir().unwrap();
    let path = dir.path().join(file);
    fs::write(&path, src).unwrap();
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    let r = Mutator::edit_file(dir.path(), query_edit(&path, "m", replacement), &journal).await;
    assert!(!r.is_error, "{:?}", r.error);
    let advs = r
        .advisory
        .iter()
        .map(|a| (a.level, a.content.clone()))
        .collect();
    (fs::read_to_string(&path).unwrap(), advs)
}

fn mismatch(
    advs: &[(AdvisoryLevel, serde_json::Value)],
) -> Option<&(AdvisoryLevel, serde_json::Value)> {
    advs.iter()
        .find(|(_, c)| c.get("indent_mismatch").is_some())
}

#[tokio::test]
async fn the_symmetric_write_back_never_warns() {
    let (out, advs) = edit("a.rs", RUST, "pub fn m(&self) -> u8 {\n        2\n    }").await;
    assert!(out.contains("        2\n    }"), "{out}");
    assert!(mismatch(&advs).is_none(), "{advs:?}");
}

#[tokio::test]
async fn a_naked_rust_body_is_written_as_sent_and_warned() {
    let naked = "pub fn m(&self) -> u8 {\n    2\n}";
    let (out, advs) = edit("a.rs", RUST, naked).await;
    assert!(
        out.contains("    pub fn m(&self) -> u8 {\n    2\n}\n}"),
        "written as sent: {out}"
    );
    let (level, c) = mismatch(&advs).expect("indent_mismatch warning");
    assert_eq!(*level, AdvisoryLevel::Warn);
    assert_eq!(c["indent_mismatch"], "function m", "{c}");
    assert_eq!(c["expected_min_indent"], 4, "{c}");
    assert_eq!(c["found_min_indent"], 0, "{c}");
}

#[tokio::test]
async fn a_naked_python_body_is_warned() {
    // Body at the `def`'s own indent: no line at column 0, still wrong.
    let (_, advs) = edit("a.py", PY, "def m(self):\n    return 2").await;
    let (level, c) = mismatch(&advs).expect("indent_mismatch warning");
    assert_eq!(*level, AdvisoryLevel::Warn);
    assert_eq!(c["expected_min_indent"], 8, "{c}");
    assert_eq!(c["found_min_indent"], 4, "{c}");
}

#[tokio::test]
async fn a_one_line_replacement_or_top_level_element_never_warns() {
    let (_, advs) = edit("a.rs", RUST, "pub fn m(&self) -> u8 { 2 }").await;
    assert!(mismatch(&advs).is_none(), "{advs:?}");
    let (_, advs) = edit("b.rs", "fn m() -> u8 {\n    1\n}\n", "fn m() -> u8 {\n2\n}").await;
    assert!(
        mismatch(&advs).is_none(),
        "top level has no indent to honour: {advs:?}"
    );
}
