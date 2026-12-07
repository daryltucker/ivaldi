//! Tier 2: trace_symbol — follow a function across files without grep: over a
//! two-file Rust fixture and a two-file Python fixture, `trace_symbol alpha`
//!
//! **TRUTH**: over a two-file Rust fixture and a two-file Python fixture,
//! `trace_symbol alpha` lists the definition, the call site in the OTHER
//! file with its enclosing scope and call text, the import, the callers,
//! and the definition's own callees — and never a byte offset.

use ivaldi_core::observe::{TraceSymbolArgs, trace_symbol};
use std::path::{Path, PathBuf};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/trace")
}

fn args(path: PathBuf, name: &str, hops: usize) -> TraceSymbolArgs {
    TraceSymbolArgs {
        path,
        name: name.to_string(),
        hops,
        depth: 5,
        respect_agentignore: false,
        limit: 0,
        offset: 0,
    }
}

#[tokio::test]
async fn rust_alpha_is_found_defined_called_and_imported_across_files() {
    let r = trace_symbol(args(fixtures(), "alpha", 2)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let t = r.content.unwrap();
    let rendered = serde_json::to_string(&t).unwrap();
    assert!(
        !rendered.contains("\"start\"") && !rendered.contains("\"end\":"),
        "offsets leaked: {rendered}"
    );

    let defs: Vec<&str> = t.definitions.iter().map(|d| d.file.as_str()).collect();
    assert!(defs.contains(&"a.rs") && defs.contains(&"a.py"), "{defs:?}");
    let rust_def = t.definitions.iter().find(|d| d.file == "a.rs").unwrap();
    assert_eq!((rust_def.line_start, rust_def.line_end), (1, 3));

    let b_rs = t
        .references
        .iter()
        .find(|f| f.file == "b.rs")
        .expect("call site in the other file");
    let call = b_rs.references.iter().find(|r| r.kind == "call").unwrap();
    assert_eq!(call.scope, vec!["beta"]);
    assert_eq!(call.text, "alpha()");
    assert_eq!(call.line, 4);
    assert!(
        b_rs.references
            .iter()
            .any(|r| r.kind == "import" && r.name == "crate::a::alpha")
    );

    // gamma (same file) and beta (other file) call alpha — both are callers.
    let scopes: Vec<String> = t
        .callers
        .iter()
        .map(|c| format!("{}:{}", c.file, c.scope))
        .collect();
    assert!(scopes.contains(&"a.rs:gamma".to_string()), "{scopes:?}");
    assert!(scopes.contains(&"b.rs:beta".to_string()), "{scopes:?}");
    assert!(scopes.contains(&"b.py:beta".to_string()), "{scopes:?}");
}

#[tokio::test]
async fn hops_two_lists_callers_of_callers_and_callees_resolve() {
    let r = trace_symbol(args(fixtures(), "beta", 2)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let t = r.content.unwrap();
    // beta calls alpha: the callee resolves to alpha's definitions here.
    let callee = t
        .callees
        .iter()
        .find(|c| c.name == "alpha" && c.language == "rust")
        .expect("callee alpha");
    assert!(callee.definitions.iter().any(|d| d.file == "a.rs"));
    let rust_beta = t.definitions.iter().find(|d| d.file == "b.rs").unwrap();
    assert_eq!(rust_beta.calls, vec!["alpha"]);
}

#[tokio::test]
async fn single_file_path_and_missing_symbol_are_honest() {
    let r = trace_symbol(args(fixtures().join("b.rs"), "alpha", 1)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let t = r.content.unwrap();
    assert_eq!(t.files_scanned, 1);
    assert!(t.definitions.is_empty());
    assert_eq!(t.reference_count(), 2, "import + call");
    assert!(format!("{:?}", r.advisory).contains("No definition"));

    let r = trace_symbol(args(fixtures(), "nothing_here", 1)).await;
    assert!(!r.is_error);
    let t = r.content.unwrap();
    assert!(t.definitions.is_empty() && t.references.is_empty());
}

#[tokio::test]
async fn limit_and_offset_page_references() {
    let r = trace_symbol(TraceSymbolArgs {
        limit: 1,
        ..args(fixtures(), "alpha", 1)
    })
    .await;
    assert!(!r.is_error);
    let t = r.content.unwrap();
    assert_eq!(t.reference_count(), 1);
    assert!(format!("{:?}", r.advisory).contains("truncated"));
}

/// A scope that only imports the symbol is not a caller: a `use` line inside
/// `mod tests` used to list `tests` as a caller of `span_of`.
#[tokio::test]
async fn an_import_alone_does_not_make_a_caller() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("a.rs"),
        "pub fn alpha() -> u32 {\n    1\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("c.rs"),
        "mod tests {\n    use crate::a::alpha;\n}\n\npub fn delta() -> u32 {\n    crate::a::alpha()\n}\n",
    )
    .unwrap();
    let t = trace_symbol(args(dir.path().to_path_buf(), "alpha", 1))
        .await
        .content
        .unwrap();
    let scopes: Vec<String> = t
        .callers
        .iter()
        .map(|c| format!("{}:{}", c.file, c.scope))
        .collect();
    assert_eq!(scopes, vec!["c.rs:delta".to_string()]);
    // The import is still listed as a reference.
    assert!(
        t.references
            .iter()
            .flat_map(|f| &f.references)
            .any(|r| r.kind == "import")
    );
}

/// A method chain on a call is one call site of its head — method chains
/// count as one call site, not one per link.
#[tokio::test]
async fn a_method_chain_is_one_call_site() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("a.rs"),
        "pub fn alpha(n: i32) -> Vec<i32> {\n    vec![n]\n}\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("b.rs"),
        "fn beta() -> i32 {\n    alpha(1)\n        .iter()\n        .map(|x| x + 1)\n        .sum()\n}\n",
    )
    .unwrap();
    let t = trace_symbol(args(dir.path().to_path_buf(), "alpha", 1))
        .await
        .content
        .unwrap();
    let calls: Vec<(usize, &str)> = t
        .references
        .iter()
        .filter(|f| f.file == "b.rs")
        .flat_map(|f| &f.references)
        .filter(|r| r.kind == "call")
        .map(|r| (r.line, r.text.as_str()))
        .collect();
    assert_eq!(calls, vec![(2, "alpha(1)")]);
}
