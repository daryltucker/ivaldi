//! Tier 2: SyntaxGuard over the wire — once per write, never on a read,
//! silent for prose, and a Python refusal names its line.

use serde_json::json;

mod common;
use common::stdio::StdioTestServer;

#[test]
fn test_mcp_syntax_guard_multi_language() {
    let mut server = StdioTestServer::new();
    server.initialize();

    // 1. Test Valid Rust File (Supported)
    server.send(write_req_helper(
        1,
        "valid.rs",
        "fn main() { println!(\"Hello World\"); }",
    ));
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    let content_items = resp["result"]["content"]
        .as_array()
        .expect("Should have content array");
    let rust_advisories = content_items
        .iter()
        .filter(|i| {
            i["text"].as_str().unwrap_or("").contains("syntax_valid")
                && i["text"].as_str().unwrap_or("").contains("0 syntax errors")
        })
        .count();
    // Exactly one: the core write path owns SyntaxGuard; the middleware used
    // to run it a second time — live use showed double advisories, so the
    // middleware path was removed.
    assert_eq!(
        rust_advisories, 1,
        "Expected exactly one syntax advisory for the Rust write: {content_items:?}"
    );

    // A read parses nothing for syntax and says nothing about it.
    server.send(json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": { "name": "read_file", "arguments": { "path": "valid.rs" } }
    }));
    let resp = server.recv();
    let read_items = resp["result"]["content"].as_array().expect("content");
    assert!(
        !read_items
            .iter()
            .any(|i| i["text"].as_str().unwrap_or("").contains("syntax_valid")),
        "read_file must not carry a SyntaxGuard advisory: {read_items:?}"
    );

    // 2. Test Invalid Python File (Supported)
    server.send(write_req_helper(
        2,
        "invalid.py",
        "def my_func(:\n  print(\"Broken\")",
    ));
    let resp = server.recv();
    assert!(resp.get("error").is_none()); // The write succeeds, but the heuristic flags it

    let content_items = resp["result"]["content"]
        .as_array()
        .expect("Should have content array");
    let py_advisory = content_items
        .iter()
        .filter_map(|i| i["text"].as_str())
        .find(|t| t.contains("The parser refused the file"));
    let py_advisory = py_advisory.expect("invalid syntax advisory for the Python file");
    assert!(
        py_advisory.contains("\"first_error_line\": 1"),
        "the Python refusal names its line: {py_advisory}"
    );

    // 3. Test Unsupported File (Should be silent)
    server.send(write_req_helper(3, "random.txt", "Just some text"));
    let resp = server.recv();
    assert!(resp.get("error").is_none());

    // Check that there is NO syntax advisory
    let content_items = resp["result"]["content"]
        .as_array()
        .expect("Should have content array");
    let has_syntax_guard = content_items.iter().any(|i| {
        i["text"].as_str().unwrap_or("").contains("syntax_valid")
            || i["text"]
                .as_str()
                .unwrap_or("")
                .contains("The parser refused the file")
    });
    assert!(
        !has_syntax_guard,
        "Expected NO syntax advisory for unsupported .txt file"
    );
}

fn write_req_helper(id: u64, path: &str, content: &str) -> serde_json::Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {
            "name": "write_file",
            "arguments": {
                "path": path,
                "content": content
            }
        }
    })
}
