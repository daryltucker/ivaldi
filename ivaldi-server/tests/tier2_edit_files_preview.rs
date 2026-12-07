//! `edit_files` preview over the wire writes nothing.
//!
//! The defect was invisible in the response: an all-preview batch wrote every
//! file and still returned a path list and diffs, exactly what a preview
//! looks like. So these assert the bytes on disk and the journal, through the
//! real binary.

use serde_json::json;
use std::fs;

mod common;
use common::stdio::StdioTestServer;

fn edit(path: &str, anchor: &str, replacement: &str, preview: bool) -> serde_json::Value {
    json!({ "path": path, "anchor": anchor, "replacement": replacement, "preview": preview })
}

#[test]
fn all_preview_batch_leaves_disk_and_journal_untouched() {
    let (temp, project) = StdioTestServer::prepare();
    fs::write(project.join("a.txt"), "VERSION 0.1.0\n").unwrap();
    fs::write(project.join("b.txt"), "v = \"0.1.0\"\n").unwrap();
    let mut server = StdioTestServer::spawn(temp, project.clone());
    server.initialize();

    server.send(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "edit_files", "arguments": { "edits": [
            edit("a.txt", "0.1.0", "0.2.0", true),
            edit("b.txt", "0.1.0", "0.2.0", true),
        ] } }
    }));
    let resp = server.recv();
    let result = &resp["result"];
    assert_eq!(result["isError"], false, "{resp}");

    assert_eq!(
        fs::read_to_string(project.join("a.txt")).unwrap(),
        "VERSION 0.1.0\n"
    );
    assert_eq!(
        fs::read_to_string(project.join("b.txt")).unwrap(),
        "v = \"0.1.0\"\n"
    );
    let journal = project.join(".ivaldi/journal.jsonl");
    let journaled = fs::read_to_string(&journal).unwrap_or_default();
    assert!(
        journaled.trim().is_empty(),
        "a preview journaled: {journaled}"
    );

    let text = result.to_string();
    assert!(text.contains("PREVIEW MODE"), "agent must be told: {resp}");
    assert!(
        text.contains("0.2.0"),
        "the would-be change is shown: {resp}"
    );
}

#[test]
fn mixed_preview_batch_is_refused_over_the_wire() {
    let (temp, project) = StdioTestServer::prepare();
    fs::write(project.join("a.txt"), "alpha\n").unwrap();
    fs::write(project.join("b.txt"), "beta\n").unwrap();
    let mut server = StdioTestServer::spawn(temp, project.clone());
    server.initialize();

    server.send(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "edit_files", "arguments": { "edits": [
            edit("a.txt", "alpha", "ALPHA", true),
            edit("b.txt", "beta", "BETA", false),
        ] } }
    }));
    let resp = server.recv();
    assert_eq!(resp["result"]["isError"], true, "{resp}");
    assert_eq!(
        fs::read_to_string(project.join("a.txt")).unwrap(),
        "alpha\n"
    );
    assert_eq!(fs::read_to_string(project.join("b.txt")).unwrap(), "beta\n");
}
