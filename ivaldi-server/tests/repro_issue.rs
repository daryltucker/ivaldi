use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

#[test]
fn test_read_file_content_is_raw_text() {
    // The outer cargo already built this binary; never `cargo run` from a test.
    let mut child = Command::new(env!("CARGO_BIN_EXE_ivaldi-server"))
        .args(["--transport", "stdio"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("Failed to spawn ivaldi-server");

    let mut stdin = child.stdin.take().expect("Failed to open stdin");
    let stdout = child.stdout.take().expect("Failed to open stdout");
    let mut reader = BufReader::new(stdout);

    // 1. Initialize
    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0" },
            "initializationOptions": {
                "session_id": "test-repro",
                "project_root": env!("CARGO_MANIFEST_DIR")
            }
        }
    });
    writeln!(stdin, "{}", serde_json::to_string(&init_request).unwrap()).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    line.clear();

    // 2. Call read_file on Cargo.toml (known file)
    let call_request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "read_file",
            "arguments": {
                "path": "Cargo.toml"
            }
        }
    });
    writeln!(stdin, "{}", serde_json::to_string(&call_request).unwrap()).unwrap();

    reader.read_line(&mut line).unwrap();
    drop(stdin);
    child.kill().ok();
    child.wait().ok();

    let response: Value = serde_json::from_str(&line).expect("Failed to parse response");
    let result = response.get("result").expect("No result field");
    let content = result
        .get("content")
        .expect("No content field")
        .as_array()
        .expect("content is not array");
    let first_item = &content[0];
    let text = first_item
        .get("text")
        .expect("No text field")
        .as_str()
        .expect("text is not string");

    println!("DEBUG TEXT: {}", text);

    // If it's the bug, text will start with '{' (JSON)
    assert!(
        !text.trim().starts_with('{'),
        "Text should be raw content, but got JSON: {}",
        text
    );
    assert!(
        text.contains("[package]"),
        "Text should contain Cargo.toml content"
    );
}
