//! `IVALDI_ENABLE_GITIGNORE` switches .gitignore filtering on for the
//! directory tools. Off by default (only `.agentignore` is honoured); `true`
//! turns it on; `false` leaves it off. Driven through the real binary.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;

mod common;
use common::stdio::StdioTestServer;

/// A project where git ignores `ignored.txt` and not `kept.txt`.
fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let (temp_dir, root) = StdioTestServer::prepare();
    fs::create_dir_all(root.join(".git")).unwrap();
    fs::write(root.join(".gitignore"), "ignored.txt\n").unwrap();
    fs::write(root.join("ignored.txt"), "x\n").unwrap();
    fs::write(root.join("kept.txt"), "x\n").unwrap();
    (temp_dir, root)
}

/// The text of a find_files call for `*.txt` under `./`.
fn find_txt(env: HashMap<&str, &str>) -> String {
    let (temp_dir, root) = project();
    let mut server = StdioTestServer::spawn_with_env(temp_dir, root, env);
    server.initialize();
    server.send(json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "find_files", "arguments": { "path": ".", "pattern": "*.txt" } }
    }));
    let resp: Value = server.recv();
    assert_eq!(
        resp["result"]["isError"], false,
        "find_files failed: {resp}"
    );
    resp["result"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn gitignore_is_off_by_default() {
    let out = find_txt(HashMap::new());
    assert!(out.contains("kept.txt"), "{out}");
    assert!(
        out.contains("ignored.txt"),
        "default must not apply .gitignore: {out}"
    );
}

#[test]
fn env_true_applies_gitignore() {
    let out = find_txt(HashMap::from([("IVALDI_ENABLE_GITIGNORE", "true")]));
    assert!(out.contains("kept.txt"), "{out}");
    assert!(
        !out.contains("ignored.txt"),
        "IVALDI_ENABLE_GITIGNORE=true must hide it: {out}"
    );
}

#[test]
fn env_false_leaves_it_off() {
    let out = find_txt(HashMap::from([("IVALDI_ENABLE_GITIGNORE", "false")]));
    assert!(
        out.contains("ignored.txt"),
        "IVALDI_ENABLE_GITIGNORE=false must not hide it: {out}"
    );
}
