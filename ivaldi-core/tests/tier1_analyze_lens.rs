use ivaldi_core::observe::analyze::{AnalyzeFileArgs, Analyzer};
use std::fs;
use tempfile::TempDir;

/// Tier1: Rust tree-sitter must find pub(crate) async fn foo via vecq, not regex
#[test]
fn tier1_analyze_file_rust_tree_sitter() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("sample.rs");
    // pub(crate) + async + fn – regex "pub fn" would miss this
    let content = r#"pub(crate) async fn foo() {}
fn bar() {}
pub struct S;
"#;
    fs::write(&path, content).unwrap();

    let args = AnalyzeFileArgs {
        path: path.clone(),
        limit: 0,
        enable_usages: false,
        with_ast: false,
    };
    let resp = Analyzer::analyze_file(args);
    assert!(
        !resp.is_error,
        "analyze_file should succeed: {:?}",
        resp.error
    );
    let analysis = resp.content.unwrap();
    // vecq should find fn foo (pub(crate) async) and fn bar
    assert!(
        analysis.symbols.iter().any(|s| s == "fn foo"),
        "symbols must contain fn foo, got {:?}",
        analysis.symbols
    );
    assert!(
        analysis.symbols.iter().any(|s| s == "fn bar"),
        "symbols should contain fn bar"
    );

    // Verify visibility pub(crate) is captured via vecq directly (not via analyze_file symbols string)
    // Use vecq to double-check that the cheat is dead
    let ftype = vecq::FileType::Rust;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let json = rt.block_on(async {
        let parsed = vecq::parse_file(content, ftype).await.unwrap();
        vecq::convert_to_json(parsed).unwrap()
    });
    let funcs = json.get("functions").and_then(|v| v.as_array()).unwrap();
    let foo = funcs
        .iter()
        .find(|f| f.get("name").and_then(|n| n.as_str()) == Some("foo"))
        .expect("foo function must exist");
    let visibility = foo
        .get("attributes")
        .and_then(|a| a.get("visibility"))
        .and_then(|v| v.as_str())
        .unwrap();
    assert_eq!(
        visibility, "pub(crate)",
        "visibility must be pub(crate), got {}",
        visibility
    );
}

/// Tier1: unsupported file type -> ast null
#[test]
fn tier1_analyze_file_unsupported() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("file.xyz");
    fs::write(&path, "some random content\nTODO: fix me\n").unwrap();

    let args = AnalyzeFileArgs {
        path: path.clone(),
        limit: 0,
        enable_usages: false,
        with_ast: false,
    };
    let resp = Analyzer::analyze_file(args);
    assert!(
        !resp.is_error,
        "unsupported should not error, but return fallback: {:?}",
        resp.error
    );
    let analysis = resp.content.unwrap();
    // For Unknown type, ast should be None (null)
    assert!(
        analysis.ast.is_none(),
        "ast should be None for unsupported type"
    );
    // symbols should be empty for unknown fallback (no regex pub fn)
    assert!(
        analysis.symbols.is_empty(),
        "symbols should be empty for unknown"
    );
}
