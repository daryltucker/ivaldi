//! Tier 2: Cedar policy gate: policies are a GATE, not an opinion.
//!
//! **TRUTH**: policies are a GATE, not an opinion. With a `forbid` rule in
//! `.ivaldi/policies/*.cedar`, the matching mutate/exec tool is refused with
//! a policy advisory; without policies the permit-all base leaves behaviour
//! unchanged.

mod common;
use common::stdio::StdioTestServer;
use serde_json::json;

fn call_write(server: &mut StdioTestServer, id: u64, path: &str) -> serde_json::Value {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "write_file", "arguments": {
            "path": path, "content": "hello\n", "overwrite": true
        }}
    }));
    server.recv()
}

#[test]
fn test_forbid_policy_refuses_write() {
    let (temp_dir, root) = StdioTestServer::prepare();
    let policy_dir = root.join(".ivaldi/policies");
    std::fs::create_dir_all(&policy_dir).expect("mkdir policies");
    std::fs::write(
        policy_dir.join("deny_writes.cedar"),
        r#"forbid(principal, action == Action::"write_file", resource);"#,
    )
    .expect("write policy");

    let mut server = StdioTestServer::spawn(temp_dir, root.clone());
    server.initialize();

    let path = root.join("blocked.txt");
    let resp = call_write(&mut server, 2, &path.to_string_lossy());
    assert_eq!(
        resp.pointer("/result/isError"),
        Some(&json!(true)),
        "write must be refused: {resp}"
    );
    let text = resp.to_string();
    assert!(text.contains("Refused by policy"), "{resp}");
    // The documented code and context: an agent can tell a policy refusal
    // from a crash (it used to be `internal_error`).
    assert_eq!(
        resp.pointer("/result/error/code"),
        Some(&json!("policy_deny")),
        "{resp}"
    );
    assert!(
        text.contains("cedar-denied"),
        "context names the policy: {resp}"
    );
    assert!(
        text.contains("forbid") || text.contains("Cedar"),
        "policy advisory present: {resp}"
    );
    assert!(!path.exists(), "no bytes written under a forbid rule");

    // Ungated observation still works with the forbid present.
    server.send(json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": { "name": "list_dir", "arguments": { "path": root.to_string_lossy() }}
    }));
    let resp = server.recv();
    assert_eq!(
        resp.pointer("/result/isError"),
        Some(&json!(false)),
        "list_dir unaffected: {resp}"
    );
}

/// A rule naming one file (its absolute path, as docs/ACL.md shows) refuses
/// that file and leaves its neighbour writable.
#[test]
fn test_forbid_one_file_by_absolute_path() {
    let (temp_dir, root) = StdioTestServer::prepare();
    let secret = root
        .canonicalize()
        .expect("canonical root")
        .join("secret.txt");
    let policy_dir = root.join(".ivaldi/policies");
    std::fs::create_dir_all(&policy_dir).expect("mkdir policies");
    std::fs::write(
        policy_dir.join("protect.cedar"),
        format!(
            r#"forbid(principal, action == Action::"write_file", resource == Resource::"{}");"#,
            secret.display()
        ),
    )
    .expect("write policy");

    let mut server = StdioTestServer::spawn(temp_dir, root.clone());
    server.initialize();

    let resp = call_write(&mut server, 2, "secret.txt");
    assert_eq!(
        resp.pointer("/result/error/code"),
        Some(&json!("policy_deny")),
        "the named file is refused: {resp}"
    );
    assert!(!secret.exists(), "no bytes written to the protected file");

    let resp = call_write(&mut server, 3, "other.txt");
    assert_eq!(
        resp.pointer("/result/isError"),
        Some(&json!(false)),
        "a file the rule does not name is still writable: {resp}"
    );
    assert!(root.join("other.txt").exists());
}

#[test]
fn test_no_policies_means_permit_all() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let path = server.root.join("free.txt");
    let resp = call_write(&mut server, 2, &path.to_string_lossy());
    assert_eq!(
        resp.pointer("/result/isError"),
        Some(&json!(false)),
        "permit-all base: {resp}"
    );
    assert!(path.exists());
}

fn call_exec(server: &mut StdioTestServer, id: u64, command: &str) -> serde_json::Value {
    server.send(json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": { "name": "run_command", "arguments": {
            "command": command, "args": [], "description": "policy gate probe"
        }}
    }));
    server.recv()
}

/// A command name with `"` or `\` still forms a valid Cedar id: with no
/// policy it is evaluated (permit-all) and merely fails to spawn, and a rule
/// naming it exactly refuses it with `policy_deny`.
#[test]
fn test_exec_gate_escapes_the_command_name() {
    let mut server = StdioTestServer::new();
    server.initialize();
    let resp = call_exec(&mut server, 2, r#"no"such\cmd"#);
    assert_ne!(
        resp.pointer("/result/error/code"),
        Some(&json!("policy_deny")),
        "no policy must not refuse it: {resp}"
    );
    drop(server);

    let (temp_dir, root) = StdioTestServer::prepare();
    let policy_dir = root.join(".ivaldi/policies");
    std::fs::create_dir_all(&policy_dir).expect("mkdir policies");
    std::fs::write(
        policy_dir.join("deny.cedar"),
        r#"forbid(principal, action == Action::"exec", resource == Command::"no\"such\\cmd");"#,
    )
    .expect("write policy");
    let mut server = StdioTestServer::spawn(temp_dir, root);
    server.initialize();
    let resp = call_exec(&mut server, 2, r#"no"such\cmd"#);
    assert_eq!(
        resp.pointer("/result/error/code"),
        Some(&json!("policy_deny")),
        "the rule names exactly this command: {resp}"
    );
    assert!(resp.to_string().contains("cedar-denied"), "{resp}");
}
