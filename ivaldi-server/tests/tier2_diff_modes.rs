//! Tier 2: agent-visible diff routing: the human/UI diff copy (`ui_diffs` →
//!
//! **TRUTH**: the human/UI diff copy (`ui_diffs` → MCP content with
//! audience "user") is emitted on every real edit. The AGENT-addressed copy
//! is a `ui_diff`-referenced advisory: present when a heuristic changed
//! something the agent didn't author (default `heuristic` mode), always
//! present under `diffs: always`, absent under `diffs: never`.

mod common;
use common::stdio::StdioTestServer;
use serde_json::json;

/// Extract all "text" fields from a tools/call MCP result.
fn texts(resp: &serde_json::Value) -> Vec<String> {
    resp.pointer("/result/content")
        .and_then(|c| c.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.get("text").and_then(|t| t.as_str()).map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn write_fixture(server: &mut StdioTestServer, id: u64, path: &str) {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "write_file", "arguments": {
            "path": path,
            "content": "parent:\n    child: old\n",
            "overwrite": true
        }}
    }));
    let resp = server.recv();
    assert!(
        resp.pointer("/result/isError") == Some(&json!(false)),
        "fixture write failed: {resp}"
    );
}

/// Edit that triggers indentation healing (naked replacement into an
/// indented site) — the heuristic case.
fn heuristic_edit(server: &mut StdioTestServer, id: u64, path: &str) -> serde_json::Value {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "edit_file", "arguments": {
            "path": path,
            "grep": "child: old",
            "replacement": "child: new"
        }}
    }));
    server.recv()
}

/// Edit that triggers no heuristics (anchor = literal splice).
fn plain_edit(server: &mut StdioTestServer, id: u64, path: &str) -> serde_json::Value {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "edit_file", "arguments": {
            "path": path,
            "anchor": "    child: old",
            "replacement": "    child: new"
        }}
    }));
    server.recv()
}

fn has_agent_diff(resp: &serde_json::Value) -> bool {
    texts(resp).iter().any(|t| {
        t.contains("ADVISORY") && t.contains("This diff is what actually landed")
            || (t.contains("ADVISORY") && t.contains("Diff of the applied edit"))
    })
}

fn has_user_diff(resp: &serde_json::Value) -> bool {
    resp.pointer("/result/content")
        .and_then(|c| c.as_array())
        .map(|items| {
            items.iter().any(|i| {
                i.pointer("/annotations/audience/0") == Some(&json!("user"))
                    && i.get("text")
                        .and_then(|t| t.as_str())
                        .is_some_and(|t| t.contains("```diff"))
            })
        })
        .unwrap_or(false)
}

#[test]
fn test_default_heuristic_mode() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let path = server.root.join("a.yaml");
    let path = path.to_string_lossy().to_string();
    write_fixture(&mut server, 2, &path);

    // Heuristic fired (indentation healing) → agent sees the diff advisory.
    let resp = heuristic_edit(&mut server, 3, &path);
    assert!(has_user_diff(&resp), "user always sees the diff: {resp}");
    assert!(
        has_agent_diff(&resp),
        "heuristic fired → agent-addressed diff advisory present: {resp}"
    );

    // Reset fixture; plain literal edit → user still sees it, agent does not.
    write_fixture(&mut server, 4, &path);
    let resp = plain_edit(&mut server, 5, &path);
    assert!(has_user_diff(&resp), "user copy unconditional: {resp}");
    assert!(
        !has_agent_diff(&resp),
        "no heuristics → no agent-addressed diff by default: {resp}"
    );
}

#[test]
fn test_session_diffs_always_and_never() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let path = server.root.join("b.yaml");
    let path = path.to_string_lossy().to_string();
    write_fixture(&mut server, 2, &path);

    // diffs: always → even a heuristic-free edit carries the agent diff.
    server.send(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "session_update", "arguments": { "diffs": "always" }}
    }));
    let resp = server.recv();
    assert!(
        resp.pointer("/result/isError") == Some(&json!(false)),
        "session_update failed: {resp}"
    );

    let resp = plain_edit(&mut server, 4, &path);
    assert!(
        has_agent_diff(&resp),
        "always mode → agent diff on plain edit: {resp}"
    );

    // diffs: never → even a heuristic edit carries no agent diff
    // (the plain heuristic advisories remain; the diff advisory is dropped).
    write_fixture(&mut server, 5, &path);
    server.send(json!({
        "jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": { "name": "session_update", "arguments": { "diffs": "never" }}
    }));
    server.recv();

    let resp = heuristic_edit(&mut server, 7, &path);
    assert!(
        !has_agent_diff(&resp),
        "never mode → no agent-addressed diff: {resp}"
    );
    assert!(
        has_user_diff(&resp),
        "user copy survives never mode: {resp}"
    );
}
