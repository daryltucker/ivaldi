//! Tier 2: slice_codebase advisories tell the truth about the payload (the count and `limit`).
//!
//! **TRUTH**: "Returned N results" counts what the tree lens actually put in
//! the payload — every directory and file node — not just the parsed files;
//! and `limit` is a list-lens cap: a tree is never silently cut, and asking
//! for a limit on a tree says so instead of pretending.

use ivaldi_core::observe::{SliceCodebaseArgs, slice_codebase};
use std::fs;
use tempfile::TempDir;

fn fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src/deep")).unwrap();
    fs::create_dir_all(root.join("docs")).unwrap();
    fs::write(root.join("src/a.rs"), "fn a() {}\n").unwrap();
    fs::write(root.join("src/deep/b.rs"), "fn b() {}\n").unwrap();
    fs::write(root.join("docs/x.md"), "# X\n").unwrap();
    fs::write(root.join("notes.unknownext"), "plain\n").unwrap();
    dir
}

fn args(root: &std::path::Path, lenses: &[&str], limit: usize) -> SliceCodebaseArgs {
    SliceCodebaseArgs {
        path: root.to_path_buf(),
        depth: 5,
        lenses: lenses.iter().map(|s| s.to_string()).collect(),
        limit,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    }
}

fn count_nodes(node: &serde_json::Value) -> usize {
    let children = node
        .get("children")
        .and_then(|c| c.as_array())
        .map(|c| c.iter().map(count_nodes).sum::<usize>())
        .unwrap_or(0);
    1 + children
}

#[tokio::test]
async fn tree_advisory_counts_every_node_in_the_payload() {
    let dir = fixture();
    let r = slice_codebase(args(dir.path(), &["tree"], 0)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let tree = &r.content.as_ref().unwrap()["tree"];
    // Nodes below the root: src, src/deep, docs + 4 files = 7.
    let nodes = count_nodes(tree) - 1;
    assert_eq!(nodes, 7, "fixture shape: {tree}");
    let info = r
        .advisory
        .iter()
        .map(|a| a.content.to_string())
        .find(|m| m.contains("Returned"))
        .expect("summary advisory present");
    assert!(
        info.contains(&format!("Returned {} results", nodes)),
        "advisory must count the {nodes} tree nodes it returned: {info}"
    );
}

#[tokio::test]
async fn limit_does_not_cut_a_tree_and_says_so() {
    let dir = fixture();
    let r = slice_codebase(args(dir.path(), &["tree"], 2)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let tree = &r.content.as_ref().unwrap()["tree"];
    assert_eq!(
        count_nodes(tree) - 1,
        7,
        "a tree is complete or refused, never cut"
    );
    let msgs: Vec<String> = r.advisory.iter().map(|a| a.content.to_string()).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("limit") && m.contains("tree") && m.contains("list")),
        "an advisory must say limit applies to list lenses, not the tree: {msgs:?}"
    );
}

#[tokio::test]
async fn structural_advisory_counts_the_page() {
    let dir = fixture();
    let r = slice_codebase(args(dir.path(), &["structural"], 1)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let page = r.content.as_ref().unwrap()["structural"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(page, 1);
    let msgs: Vec<String> = r.advisory.iter().map(|a| a.content.to_string()).collect();
    assert!(
        msgs.iter().any(|m| m.contains("Returned 1 results")),
        "{msgs:?}"
    );
}
