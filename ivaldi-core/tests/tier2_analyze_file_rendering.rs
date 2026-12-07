// analyze_file rendering contract (Markdown markers and counts, indentation,
// per-language spelling, list truncation):
//
// - a Markdown header or list item is listed as written (`## Tasks`,
//   `- [ ] Ship it`), never with a second marker in front;
// - indentation complexity counts a tab as one level, exactly like four
//   spaces, so a tab-indented file is not "flat";
// - a Python function is listed as `def name`, a Go function as `func name`;
//   the Rust spelling `fn` is Rust's, not everyone's;
// - a Markdown file's `ast` carries the Markdown counts (headers, list
//   items, code blocks, tables, paragraphs) instead of all-zero code counts;
// - a cut list says so in a structured field, never by smuggling a
//   `"... (truncated)"` string into the list of symbols.
//
// Every test drives `Analyzer::analyze_file`, the entry point the MCP tool
// dispatches to.
use ivaldi_core::observe::analyze::{AnalyzeFileArgs, Analyzer, FileAnalysis};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

fn analyze(path: &Path) -> FileAnalysis {
    let resp = Analyzer::analyze_file(AnalyzeFileArgs {
        path: path.to_path_buf(),
        limit: 0,
        enable_usages: false,
        with_ast: false,
    });
    assert!(!resp.is_error, "analyze_file failed: {:?}", resp.error);
    resp.content.unwrap()
}

#[test]
fn markdown_symbols_are_listed_as_written() {
    let dir = TempDir::new().unwrap();
    let md = dir.path().join("plan.md");
    fs::write(
        &md,
        "# Project\n\n## Tasks\n\n- [ ] Ship it\n- [x] Done\n\n### Sub\n\n1. first\n",
    )
    .unwrap();
    let a = analyze(&md);
    for want in [
        "# Project",
        "## Tasks",
        "### Sub",
        "- [ ] Ship it",
        "- [x] Done",
    ] {
        assert!(
            a.symbols.iter().any(|s| s == want),
            "expected {want:?} verbatim in {:?}",
            a.symbols
        );
    }
    for s in &a.symbols {
        assert!(
            !s.starts_with("# #") && !s.starts_with("- -") && !s.starts_with("# ##"),
            "doubled marker in {s:?}"
        );
    }
}

#[test]
fn markdown_ast_carries_markdown_counts() {
    let dir = TempDir::new().unwrap();
    let md = dir.path().join("doc.md");
    fs::write(
        &md,
        "# Title\n\nIntro paragraph.\n\n## Tasks\n\n- [ ] one\n- [ ] two\n\n```rust\nfn x() {}\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n",
    )
    .unwrap();
    let a = analyze(&md);
    let ast = a
        .ast
        .expect("Markdown is a vecq-supported type; ast must be present");
    assert_eq!(ast.headers, 2, "two headings");
    assert_eq!(ast.list_items, 2, "two list items");
    assert_eq!(ast.code_blocks, 1, "one fenced block");
    assert_eq!(ast.tables, 1, "one table");
    assert!(ast.paragraphs >= 1, "the intro paragraph is counted");
    assert_eq!(ast.functions, 0, "code counts stay zero for Markdown");
}

#[test]
fn tabs_count_as_indentation_like_four_spaces() {
    let dir = TempDir::new().unwrap();
    let spaces = dir.path().join("spaces.py");
    let tabs = dir.path().join("tabs.py");
    fs::write(
        &spaces,
        "def f(x):\n    if x:\n        if x > 1:\n            return 1\n    return 0\n",
    )
    .unwrap();
    fs::write(
        &tabs,
        "def f(x):\n\tif x:\n\t\tif x > 1:\n\t\t\treturn 1\n\treturn 0\n",
    )
    .unwrap();
    let a = analyze(&spaces);
    let b = analyze(&tabs);
    assert!(a.complexity_score > 0, "space-indented file has depth");
    assert_eq!(
        b.complexity_score, a.complexity_score,
        "a tab is one indentation level, same as four spaces"
    );
    assert_eq!(b.ast.unwrap().complexity, a.ast.unwrap().complexity);
}

#[test]
fn function_prefix_follows_the_language() {
    let dir = TempDir::new().unwrap();
    let py = dir.path().join("m.py");
    let go = dir.path().join("m.go");
    let rs = dir.path().join("m.rs");
    fs::write(&py, "def alpha():\n    return 1\n").unwrap();
    fs::write(&go, "package m\n\nfunc Alpha() int {\n\treturn 1\n}\n").unwrap();
    fs::write(&rs, "fn alpha() -> u32 {\n    1\n}\n").unwrap();
    assert!(
        analyze(&py).symbols.contains(&"def alpha".to_string()),
        "Python functions are `def`"
    );
    assert!(
        analyze(&go).symbols.contains(&"func Alpha".to_string()),
        "Go functions are `func`"
    );
    assert!(analyze(&rs).symbols.contains(&"fn alpha".to_string()));
}

#[test]
fn a_cut_list_is_reported_structurally() {
    let dir = TempDir::new().unwrap();
    let rs = dir.path().join("many.rs");
    let mut src = String::new();
    for i in 0..60 {
        src.push_str(&format!("fn f{i}() {{}}\n"));
    }
    fs::write(&rs, src).unwrap();
    let a = analyze(&rs);
    assert_eq!(a.symbols.len(), 50, "lists an agent sees are capped at 50");
    assert!(
        a.symbols.iter().all(|s| s.starts_with("fn f")),
        "no marker string inside the list: {:?}",
        a.symbols.last()
    );
    assert_eq!(
        a.truncated.get("symbols").copied(),
        Some(60),
        "the structured field names the cut list and its full size"
    );
    assert_eq!(a.ast.unwrap().functions, 60, "the count is the full count");
}
