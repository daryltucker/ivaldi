//! Tier 2: unknown arguments are refused, never dropped.
//!
//! **TRUTH**: every served schema says `additionalProperties: false`, and
//! the server now means it. A misspelled or renamed argument is an
//! `invalid_arg` refusal that names the field and lists the accepted ones,
//! and nothing runs: `prevew: true` on `edit_file` used to write for real,
//! `root` on `session_init` (renamed to `cwd`) was accepted and ignored.
//! One test per tool family, each with the correctly spelled control call
//! so a broken server cannot pass by refusing everything.

mod common;
use common::stdio::StdioTestServer;
use serde_json::{Value, json};
use std::fs;

fn call(server: &mut StdioTestServer, id: u64, name: &str, args: Value) -> Value {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": name, "arguments": args }
    }));
    server.recv()
}

fn is_error(resp: &Value) -> bool {
    resp.pointer("/result/isError") == Some(&json!(true))
}

fn error_code(resp: &Value) -> &str {
    resp.pointer("/result/error/code")
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn error_message(resp: &Value) -> String {
    resp.pointer("/result/error/message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The refusal names the tool, the bad field and the accepted fields.
fn assert_unknown_field(resp: &Value, tool: &str, field: &str) {
    assert!(is_error(resp), "{tool}: must refuse `{field}`: {resp}");
    assert_eq!(error_code(resp), "invalid_arg", "{resp}");
    let msg = error_message(resp);
    assert!(msg.contains(tool), "names the tool: {msg}");
    assert!(msg.contains(field), "names the field: {msg}");
    // serde spells the accepted set three ways: `expected one of ...`,
    // `expected `id`` for a single field, `there are no fields` for none.
    assert!(
        msg.contains("expected") || msg.contains("there are no fields"),
        "lists the accepted fields: {msg}"
    );
}

fn journal_is_empty(root: &std::path::Path) -> bool {
    fs::read_to_string(root.join(".ivaldi/journal.jsonl"))
        .unwrap_or_default()
        .trim()
        .is_empty()
}

#[test]
fn mutating_tools_refuse_unknown_fields_and_write_nothing() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let root = server.root.clone();
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    fs::write(root.join("t.md"), "# T\n\n- [ ] one\n").unwrap();

    // edit_file: the live proof — `prevew` wrote for real.
    let r = call(
        &mut server,
        2,
        "edit_file",
        json!({ "path": "a.txt", "anchor": "alpha", "replacement": "ALPHA", "prevew": true }),
    );
    assert_unknown_field(&r, "edit_file", "prevew");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha\n");

    let r = call(
        &mut server,
        3,
        "write_file",
        json!({ "path": "b.txt", "content": "x", "overwite": true }),
    );
    assert_unknown_field(&r, "write_file", "overwite");
    assert!(!root.join("b.txt").exists());

    // Nested strictness: a bad key inside edits[].
    let r = call(
        &mut server,
        4,
        "edit_files",
        json!({ "edits": [{ "path": "a.txt", "anchor": "alpha", "replacement": "X", "prevew": true }] }),
    );
    assert_unknown_field(&r, "edit_files", "prevew");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha\n");

    let r = call(
        &mut server,
        5,
        "rename_symbol",
        json!({ "path": "a.txt", "old_name": "alpha", "new_name": "beta", "scop": "file" }),
    );
    assert_unknown_field(&r, "rename_symbol", "scop");

    let r = call(
        &mut server,
        6,
        "toggle_checkbox",
        json!({ "path": "t.md", "pattern": "one", "sate": "checked" }),
    );
    assert_unknown_field(&r, "toggle_checkbox", "sate");
    assert_eq!(
        fs::read_to_string(root.join("t.md")).unwrap(),
        "# T\n\n- [ ] one\n"
    );

    let r = call(
        &mut server,
        7,
        "append_to_section",
        json!({ "path": "t.md", "section": "T", "content": "- [ ] two", "positon": "end" }),
    );
    assert_unknown_field(&r, "append_to_section", "positon");

    // undo takes no arguments any more; the removed `path` is refused, not ignored.
    let r = call(&mut server, 8, "undo", json!({ "path": "a.txt" }));
    assert_unknown_field(&r, "undo", "path");

    assert!(journal_is_empty(&root), "nothing ran, nothing journaled");

    // Control: the correctly spelled call works.
    let r = call(
        &mut server,
        9,
        "edit_file",
        json!({ "path": "a.txt", "anchor": "alpha", "replacement": "ALPHA", "preview": true }),
    );
    assert!(!is_error(&r), "{r}");
    assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "alpha\n");
}

#[test]
fn observation_tools_refuse_unknown_fields() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let root = server.root.clone();
    fs::write(root.join("a.rs"), "pub fn alpha() {}\n").unwrap();

    let r = call(
        &mut server,
        2,
        "read_file",
        json!({ "path": "a.rs", "from": 1 }),
    );
    assert_unknown_field(&r, "read_file", "from");
    let r = call(&mut server, 3, "read_files", json!({ "path": ["a.rs"] }));
    assert_unknown_field(&r, "read_files", "path");
    let r = call(
        &mut server,
        4,
        "search_code",
        json!({ "path": ".", "querry": ".functions[]" }),
    );
    assert_unknown_field(&r, "search_code", "querry");
    let r = call(
        &mut server,
        5,
        "search_text",
        json!({ "path": ".", "pattern": "alpha", "ignorecase": true }),
    );
    assert_unknown_field(&r, "search_text", "ignorecase");
    let r = call(
        &mut server,
        6,
        "trace_symbol",
        json!({ "path": ".", "name": "alpha", "hop": 2 }),
    );
    assert_unknown_field(&r, "trace_symbol", "hop");
    let r = call(
        &mut server,
        7,
        "analyze_file",
        json!({ "path": "a.rs", "with_usages": true }),
    );
    assert_unknown_field(&r, "analyze_file", "with_usages");
    let r = call(
        &mut server,
        8,
        "analyze_dir",
        json!({ "path": ".", "depth": 2 }),
    );
    assert_unknown_field(&r, "analyze_dir", "depth");
    // tree injects its own with_ast and must still refuse a stranger.
    let r = call(&mut server, 9, "tree", json!({ "path": ".", "depth": 2 }));
    assert_unknown_field(&r, "tree", "depth");
    let r = call(
        &mut server,
        10,
        "slice_codebase",
        json!({ "path": ".", "lens": ["tree"] }),
    );
    assert_unknown_field(&r, "slice_codebase", "lens");
    let r = call(
        &mut server,
        11,
        "find_files",
        json!({ "path": ".", "patern": "*.rs" }),
    );
    assert_unknown_field(&r, "find_files", "patern");
    let r = call(
        &mut server,
        12,
        "list_dir",
        json!({ "path": ".", "hidden": true }),
    );
    assert_unknown_field(&r, "list_dir", "hidden");

    // Control.
    let r = call(
        &mut server,
        13,
        "read_file",
        json!({ "path": "a.rs", "from_line": 1 }),
    );
    assert!(!is_error(&r), "{r}");
}

#[test]
fn git_read_refuses_unknown_fields_and_names_per_action_requirements() {
    let (temp, root) = StdioTestServer::prepare();
    let repo = git2::Repository::init(&root).unwrap();
    fs::write(root.join("a.txt"), "alpha\n").unwrap();
    {
        let mut index = repo.index().unwrap();
        index.add_path(std::path::Path::new("a.txt")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("t", "t@example.com").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "init", &tree, &[])
            .unwrap();
    }
    let mut server = StdioTestServer::spawn(temp, root);
    server.initialize();

    // The old unit test sent exactly this and it "passed" by ignoring max_count.
    let r = call(
        &mut server,
        2,
        "git_read",
        json!({ "action": "log", "max_count": 3 }),
    );
    assert_unknown_field(&r, "git_read", "max_count");

    // diff needs `from`; the served schema lists only `action` as required,
    // so the runtime says what the action needs.
    let r = call(&mut server, 3, "git_read", json!({ "action": "diff" }));
    assert!(is_error(&r), "{r}");
    assert_eq!(error_code(&r), "invalid_arg", "{r}");
    let msg = error_message(&r);
    assert!(msg.contains("diff") && msg.contains("from"), "{msg}");

    // Control.
    let r = call(
        &mut server,
        4,
        "git_read",
        json!({ "action": "log", "limit": 3 }),
    );
    assert!(!is_error(&r), "{r}");
}

#[test]
fn session_and_command_tools_refuse_unknown_fields() {
    let mut server = StdioTestServer::new();
    server.initialize();

    // `root` was renamed to `cwd` (47adcbf); the old name is refused, not ignored.
    let r = call(
        &mut server,
        2,
        "session_init",
        json!({ "id": "s", "root": "/nowhere" }),
    );
    assert_unknown_field(&r, "session_init", "root");
    let r = call(&mut server, 3, "session_update", json!({ "labl": "x" }));
    assert_unknown_field(&r, "session_update", "labl");
    let r = call(&mut server, 4, "session_get", json!({ "session": "x" }));
    assert_unknown_field(&r, "session_get", "session");
    let r = call(&mut server, 5, "session_list", json!({ "all": true }));
    assert_unknown_field(&r, "session_list", "all");

    let r = call(
        &mut server,
        6,
        "run_command",
        json!({ "command": "true", "args": [], "description": "no-op", "descripton": "x" }),
    );
    assert_unknown_field(&r, "run_command", "descripton");

    // Control: with the required description, the command runs.
    let r = call(
        &mut server,
        7,
        "run_command",
        json!({ "command": "true", "args": [], "description": "exit 0 for the test" }),
    );
    assert!(!is_error(&r), "{r}");
}

#[test]
fn run_command_requires_a_description() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let r = call(
        &mut server,
        2,
        "run_command",
        json!({ "command": "true", "args": [] }),
    );
    assert!(is_error(&r), "{r}");
    assert_eq!(error_code(&r), "invalid_arg", "{r}");
    assert!(error_message(&r).contains("description"), "{r}");

    let r = call(
        &mut server,
        3,
        "run_command",
        json!({ "command": "true", "args": [], "description": "   " }),
    );
    assert!(is_error(&r), "a blank description is no description: {r}");
    assert_eq!(error_code(&r), "invalid_arg", "{r}");

    // The served schema requires it too.
    server.send(json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {} }));
    let list = server.recv();
    let tool = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "run_command")
        .expect("run_command served");
    let required = tool["inputSchema"]["required"].as_array().unwrap();
    assert!(
        required.iter().any(|r| r == "description"),
        "served required: {required:?}"
    );
}

#[test]
fn a_missing_required_field_is_invalid_arg_not_internal_error() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let r = call(&mut server, 2, "write_file", json!({ "path": "x.txt" }));
    assert!(is_error(&r), "{r}");
    assert_eq!(
        error_code(&r),
        "invalid_arg",
        "a bad argument is the agent's to fix: {r}"
    );
    assert!(error_message(&r).contains("content"), "{r}");
}
