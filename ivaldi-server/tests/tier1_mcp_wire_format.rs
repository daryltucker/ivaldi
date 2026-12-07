//! Tier 1: MCP Wire Format Tests
//!
//! These tests validate the EXACT JSON-RPC output that ivaldi-server produces.
//! They spawn the actual server binary and test real stdio communication.
//!
//! If these tests fail, MCP clients like Claude Desktop WILL NOT WORK.
//! DO NOT ignore failures in this file.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

/// Helper: spawn ivaldi-server and send a request, return the response
fn send_mcp_request(request: &Value) -> Value {
    let temp_dir = tempfile::tempdir().expect("Failed to create temp dir");
    let config_path = temp_dir.path().join("sessions.toml");

    // The binary cargo just built — never `ivaldi-server` from PATH, which
    // validated whatever happened to be installed, not the code under test.
    let mut child = Command::new(env!("CARGO_BIN_EXE_ivaldi-server"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .env("IVALDI_CONFIG", config_path.to_str().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("Failed to spawn ivaldi-server");

    let mut stdin = child.stdin.take().expect("Failed to open stdin");
    let stdout = child.stdout.take().expect("Failed to open stdout");

    // Send the request
    let request_str = serde_json::to_string(request).unwrap();
    writeln!(stdin, "{}", request_str).expect("Failed to write to stdin");
    drop(stdin); // Close stdin to signal EOF

    // Read the response
    let reader = BufReader::new(stdout);
    let mut response_line = String::new();
    for line in reader.lines() {
        if let Ok(line) = line
            && !line.trim().is_empty()
        {
            response_line = line;
            break;
        }
    }

    child.kill().ok();
    child.wait().ok();

    serde_json::from_str(&response_line)
        .unwrap_or_else(|_| panic!("Failed to parse response as JSON: {}", response_line))
}

/// Test: MCP initialize request returns proper JSON-RPC response
#[test]
fn test_mcp_initialize_returns_jsonrpc_envelope() {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {
                "name": "test-client",
                "version": "1.0.0"
            },
            "initializationOptions": {
                "session_id": "test-session",
                "project_root": env!("CARGO_MANIFEST_DIR")
            }
        }
    });

    let response = send_mcp_request(&request);

    // MUST have jsonrpc field
    assert_eq!(
        response.get("jsonrpc").and_then(|v| v.as_str()),
        Some("2.0"),
        "Response must have jsonrpc: '2.0'. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // MUST have matching id
    assert_eq!(
        response.get("id").and_then(|v| v.as_i64()),
        Some(1),
        "Response must have id: 1. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // MUST have result field (not error)
    assert!(
        response.get("result").is_some(),
        "Response must have 'result' field. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // result MUST contain protocolVersion
    let result = response.get("result").unwrap();
    assert!(
        result.get("protocolVersion").is_some(),
        "result must contain 'protocolVersion'. Got: {}",
        serde_json::to_string_pretty(&result).unwrap()
    );

    // result MUST contain serverInfo
    assert!(
        result.get("serverInfo").is_some(),
        "result must contain 'serverInfo'. Got: {}",
        serde_json::to_string_pretty(&result).unwrap()
    );

    // result MUST contain capabilities
    assert!(
        result.get("capabilities").is_some(),
        "result must contain 'capabilities'. Got: {}",
        serde_json::to_string_pretty(&result).unwrap()
    );
}

/// Test: MCP tools/list request returns proper JSON-RPC response
#[test]
fn test_mcp_tools_list_returns_jsonrpc_envelope() {
    // First initialize
    let init_request = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "test", "version": "1.0" },
            "initializationOptions": {
                "session_id": "test-session-tools-list",
                "project_root": env!("CARGO_MANIFEST_DIR")
            }
        }
    });

    // The binary cargo just built — never `ivaldi-server` from PATH, which
    // validated whatever happened to be installed, not the code under test.
    let mut child = Command::new(env!("CARGO_BIN_EXE_ivaldi-server"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("Failed to spawn ivaldi-server");

    let mut stdin = child.stdin.take().expect("Failed to open stdin");
    let stdout = child.stdout.take().expect("Failed to open stdout");
    let mut reader = BufReader::new(stdout);

    // Send initialize
    writeln!(stdin, "{}", serde_json::to_string(&init_request).unwrap()).unwrap();

    // Read initialize response
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    line.clear();

    // Send tools/list
    let tools_request = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    writeln!(stdin, "{}", serde_json::to_string(&tools_request).unwrap()).unwrap();

    // Read tools/list response
    reader.read_line(&mut line).unwrap();
    drop(stdin);
    child.kill().ok();
    child.wait().ok();

    let response: Value = serde_json::from_str(&line)
        .unwrap_or_else(|_| panic!("Failed to parse tools/list response: {}", line));

    // MUST have jsonrpc field
    assert_eq!(
        response.get("jsonrpc").and_then(|v| v.as_str()),
        Some("2.0"),
        "Response must have jsonrpc: '2.0'. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // MUST have matching id
    assert_eq!(
        response.get("id").and_then(|v| v.as_i64()),
        Some(2),
        "Response must have id: 2. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // MUST have result field
    assert!(
        response.get("result").is_some(),
        "Response must have 'result' field. Got: {}",
        serde_json::to_string_pretty(&response).unwrap()
    );

    // result MUST contain tools array
    let result = response.get("result").unwrap();
    assert!(
        result.get("tools").is_some() && result.get("tools").unwrap().is_array(),
        "result must contain 'tools' array. Got: {}",
        serde_json::to_string_pretty(&result).unwrap()
    );

    // tools array MUST have at least one tool
    let tools = result.get("tools").unwrap().as_array().unwrap();
    assert!(!tools.is_empty(), "tools array must not be empty");

    // Each tool MUST have name, description, inputSchema
    for tool in tools {
        assert!(
            tool.get("name").is_some(),
            "Each tool must have 'name'. Got: {}",
            serde_json::to_string_pretty(&tool).unwrap()
        );
        assert!(
            tool.get("description").is_some(),
            "Each tool must have 'description'. Got: {}",
            serde_json::to_string_pretty(&tool).unwrap()
        );
        assert!(
            tool.get("inputSchema").is_some(),
            "Each tool must have 'inputSchema'. Got: {}",
            serde_json::to_string_pretty(&tool).unwrap()
        );
    }
}
