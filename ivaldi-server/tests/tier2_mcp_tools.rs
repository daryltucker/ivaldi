use serde_json::json;
use std::fs;

mod common;
use common::stdio::StdioTestServer;

#[test]
fn test_mcp_find_files() {
    let mut server = StdioTestServer::new();

    // Setup files
    fs::create_dir_all(server.root.join("src")).unwrap();
    fs::write(server.root.join("src/main.rs"), "fn main() {}").unwrap();
    fs::write(server.root.join("README.md"), "# Readme").unwrap();

    server.initialize();

    // Find Files
    let find_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "find_files",
            "arguments": {
                "pattern": "*.rs",
                "path": server.root.to_str().unwrap()
            }
        }
    });

    server.send(find_req);
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    let result_str = resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(result_str.contains("src/main.rs"));
    assert!(!result_str.contains("README.md"));
}

#[test]
fn test_mcp_list_dir() {
    let mut server = StdioTestServer::new();

    fs::create_dir_all(server.root.join("subdir")).unwrap();
    fs::write(server.root.join("file1.txt"), "").unwrap();

    server.initialize();

    // List Dir
    let list_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "list_dir",
            "arguments": {
                "path": server.root.to_str().unwrap()
            }
        }
    });

    server.send(list_req);
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    let result_str = resp["result"]["content"][0]["text"].as_str().unwrap();
    assert!(result_str.contains("file1.txt"));
    assert!(result_str.contains("subdir"));
}

#[test]
fn test_mcp_edit_file() {
    let mut server = StdioTestServer::new();
    let file_path = server.root.join("edit.txt");
    fs::write(&file_path, "line1\nline2\nline3").unwrap();

    server.initialize();

    // Edit File
    let edit_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "edit_file",
            "arguments": {
                "path": file_path.to_str().unwrap(),
                "from_line": 2,
                "to_line": 2,
                "replacement": "MODIFIED"
            }
        }
    });

    server.send(edit_req);
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    let content = fs::read_to_string(&file_path).unwrap();
    assert!(content.contains("MODIFIED"));
}

#[test]
fn test_mcp_undo() {
    let mut server = StdioTestServer::new();
    let file_path = server.root.join("undo.txt");
    fs::write(&file_path, "INITIAL").unwrap();

    server.initialize();

    // 1. Overwrite
    let write_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "write_file",
            "arguments": {
                "path": file_path.to_str().unwrap(),
                "content": "MODIFIED",
                "overwrite": true
            }
        }
    });
    server.send(write_req);
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    // 2. Undo
    let undo_req = json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "undo",
            "arguments": {

            }
        }
    });
    server.send(undo_req);
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    // Check rollback
    let content = fs::read_to_string(&file_path).unwrap();
    assert_eq!(content, "INITIAL");
}

/// One sweep exercising the read-only analysis dispatch arms over the wire:
/// analyze_file, analyze_dir, tree, slice_codebase, search_code, read_files,
/// git_read, session_list/get, rename_symbol.
#[test]
fn test_mcp_analysis_and_session_dispatch_sweep() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let root = server.root.clone();
    fs::write(
        root.join("lib.rs"),
        "pub fn alpha() {}\n\npub fn beta() {}\n",
    )
    .unwrap();
    fs::write(root.join("notes.md"), "# Title\n\n- item\n").unwrap();

    let mut id = 1u64;
    let mut call = |name: &str, args: serde_json::Value| {
        id += 1;
        server.send(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }));
        let resp = server.recv();
        assert_eq!(
            resp.pointer("/result/isError"),
            Some(&json!(false)),
            "{name} failed: {resp}"
        );
        resp
    };

    let resp = call(
        "analyze_file",
        json!({ "path": root.join("lib.rs").to_string_lossy() }),
    );
    assert!(resp.to_string().contains("alpha"));

    call("analyze_dir", json!({ "path": root.to_string_lossy() }));

    let resp = call("tree", json!({ "path": root.to_string_lossy() }));
    assert!(
        resp.to_string().contains("functions"),
        "tree is annotated: {resp}"
    );

    let resp = call(
        "slice_codebase",
        json!({ "path": root.to_string_lossy(), "lenses": ["structural"] }),
    );
    assert!(resp.to_string().contains("alpha"), "{resp}");

    let resp = call(
        "search_code",
        json!({ "path": root.to_string_lossy(), "category": "functions" }),
    );
    assert!(resp.to_string().contains("beta"), "{resp}");

    let resp = call(
        "read_files",
        json!({ "paths": [root.join("lib.rs").to_string_lossy(), root.join("notes.md").to_string_lossy()] }),
    );
    assert!(resp.to_string().contains("Title"), "{resp}");

    call("session_list", json!({}));
    call("session_get", json!({}));

    let resp = call(
        "rename_symbol",
        json!({
            "path": root.join("lib.rs").to_string_lossy(),
            "old_name": "beta",
            "new_name": "gamma"
        }),
    );
    assert!(!resp.to_string().contains("Tool not found"), "{resp}");
    let content = fs::read_to_string(root.join("lib.rs")).unwrap();
    assert!(content.contains("pub fn gamma"), "{content}");

    // git_read degrades gracefully outside a repo (or works inside one) —
    // the dispatch arm itself must not error at the protocol level.
    id += 1;
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "git_read", "arguments": { "action": "log", "limit": 1 } }
    }));
    let resp = server.recv();
    assert!(resp.get("result").is_some(), "git_read dispatched: {resp}");
}

/// The OpenAI response-mode formatting path over the wire.
#[test]
fn test_openai_response_mode_formats_calls() {
    let (temp_dir, root) = StdioTestServer::prepare();
    let mut env = std::collections::HashMap::new();
    env.insert("IVALDI_RESPONSE_MODE", "openai");
    let mut server = StdioTestServer::spawn_with_env(temp_dir, root.clone(), env);
    server.initialize();

    server.send(json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "write_file", "arguments": {
            "path": root.join("x.txt").to_string_lossy(),
            "content": "hi\n", "overwrite": true
        }}
    }));
    let resp = server.recv();
    assert_eq!(resp["jsonrpc"], "2.0", "still a JSON-RPC envelope: {resp}");
    assert!(root.join("x.txt").exists(), "write happened");

    // Error path in openai mode
    server.send(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "read_file", "arguments": {
            "path": root.join("missing.txt").to_string_lossy()
        }}
    }));
    let resp = server.recv();
    assert!(
        resp.to_string().to_lowercase().contains("error"),
        "error surfaced in openai mode: {resp}"
    );
}

/// Unknown method and unknown tool over the wire: structured errors, server survives.
#[test]
fn test_unknown_method_and_tool_errors() {
    let mut server = StdioTestServer::new();
    server.initialize();

    server.send(json!({ "jsonrpc": "2.0", "id": 2, "method": "no/such/method", "params": {} }));
    let resp = server.recv();
    assert!(resp.get("error").is_some(), "unknown method errors: {resp}");

    server.send(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "kaleidoscope", "arguments": {} }
    }));
    let resp = server.recv();
    assert!(
        resp.to_string().contains("kaleidoscope")
            || resp.to_string().to_lowercase().contains("error"),
        "unknown tool surfaces an error: {resp}"
    );
}
