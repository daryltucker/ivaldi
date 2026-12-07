//! `./` is where the client opened us; the ceiling bounds every path.
//!
//! Wire-level pins for the path model, driven through the real binary
//! (CARGO_BIN_EXE_ivaldi-server, spawned with its cwd in a temp project):
//!
//! - a stale persisted session row never decides `./` — every unnamed client
//!   used to attach the shared `default` row, so a server opened in one
//!   project resolved relative paths against whichever directory first
//!   created that row (in one observed case, a different tree for months);
//! - a relative path joins `./` and nothing else — no project-root-first
//!   lookup, no `IVALDI_ROOT` tier, no `$HOME` fallthrough;
//! - every path a tool touches, relative or absolute, nested or top-level,
//!   is refused outside the ceiling (`IVALDI_ROOT`, else the project root),
//!   including `..` and symlink escapes;
//! - mutations journal into `./.ivaldi/`, never a walked-up ancestor.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

mod common;
use common::stdio::StdioTestServer;

/// Send one tools/call and return its `result` object.
fn call(server: &mut StdioTestServer, id: u64, name: &str, arguments: Value) -> Value {
    server.send(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": arguments }
    }));
    let resp = server.recv();
    assert_eq!(resp["id"], id, "response id mismatch: {resp}");
    resp["result"].clone()
}

/// All text blocks of a result, joined — content and advisories alike.
fn text(result: &Value) -> String {
    result["content"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

fn is_error(result: &Value) -> bool {
    result["isError"] == true
}

fn initialize(server: &mut StdioTestServer, options: Value) -> Value {
    server.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": { "initializationOptions": options }
    }));
    let resp = server.recv();
    assert!(resp.get("error").is_none(), "initialize failed: {resp}");
    resp["result"].clone()
}

/// A stale shared `default` row, rooted in `elsewhere`, exactly as found on
/// in the field (`~/.config/ivaldi/sessions.toml`, created months earlier by
/// a client opened in another tree).
fn plant_stale_default(config_dir: &Path, elsewhere: &Path) {
    fs::create_dir_all(config_dir).unwrap();
    let row = format!(
        "[sessions.default]\nid = \"default\"\nroot = \"{p}\"\nproject_root = \"{p}\"\n\
         created_at = \"2026-08-24T07:33:07Z\"\nlast_active = \"2026-12-06T05:29:11Z\"\n\
         [sessions.default.metadata]\nlabel = \"stale\"\n",
        p = elsewhere.display()
    );
    fs::write(config_dir.join("sessions.toml"), row).unwrap();
}

#[test]
fn stale_default_session_never_decides_dot() {
    let (temp, project) = StdioTestServer::prepare();
    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(project.join("README.md"), "project readme\n").unwrap();
    fs::write(elsewhere.join("README.md"), "WRONG TREE readme\n").unwrap();
    plant_stale_default(&temp.path().join("config"), &elsewhere);

    let mut server = StdioTestServer::spawn(temp, project);
    let init = initialize(&mut server, json!({}));
    assert_ne!(
        init["session"]["id"], "default",
        "unnamed clients must not share one persisted session"
    );

    let result = call(&mut server, 2, "read_file", json!({ "path": "README.md" }));
    assert!(!is_error(&result), "read failed: {result}");
    assert!(
        text(&result).contains("project readme"),
        "./ must be the process cwd, not a stale stored root: {result}"
    );
}

#[test]
fn relative_path_never_falls_through_to_home() {
    let (temp, project) = StdioTestServer::prepare();
    let home = temp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join(".secret"), "HOME SECRET\n").unwrap();

    let home_str = home.to_string_lossy().to_string();
    let env = HashMap::from([("HOME", home_str.as_str())]);
    let mut server = StdioTestServer::spawn_with_env(temp, project, env);
    initialize(&mut server, json!({}));

    let result = call(&mut server, 2, "read_file", json!({ "path": ".secret" }));
    assert!(is_error(&result), "a missing ./.secret must fail: {result}");
    assert!(
        !text(&result).contains("HOME SECRET"),
        "relative paths must never resolve into $HOME: {result}"
    );
}

#[test]
fn dotdot_escape_is_refused() {
    let (temp, project) = StdioTestServer::prepare();
    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("note.txt"), "outside\n").unwrap();

    let mut server = StdioTestServer::spawn(temp, project);
    initialize(&mut server, json!({}));

    let result = call(
        &mut server,
        2,
        "read_file",
        json!({ "path": "../elsewhere/note.txt" }),
    );
    assert!(
        is_error(&result),
        "`..` out of the ceiling must refuse: {result}"
    );
    assert!(text(&result).contains("outside_root"), "{result}");
}

#[test]
fn absolute_path_outside_ceiling_is_refused_for_reads_and_writes() {
    let (temp, project) = StdioTestServer::prepare();
    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let outside = elsewhere.join("note.txt");
    fs::write(&outside, "outside\n").unwrap();

    let mut server = StdioTestServer::spawn(temp, project);
    initialize(&mut server, json!({}));

    let read = call(
        &mut server,
        2,
        "read_file",
        json!({ "path": outside.to_string_lossy() }),
    );
    assert!(
        is_error(&read),
        "read outside the ceiling must refuse: {read}"
    );
    assert!(text(&read).contains("outside_root"), "{read}");

    let write = call(
        &mut server,
        3,
        "write_file",
        json!({ "path": outside.to_string_lossy(), "content": "x", "overwrite": true }),
    );
    assert!(
        is_error(&write),
        "write outside the ceiling must refuse: {write}"
    );
    assert_eq!(fs::read_to_string(&outside).unwrap(), "outside\n");
}

#[test]
fn symlink_escape_is_refused() {
    let (temp, project) = StdioTestServer::prepare();
    let elsewhere = temp.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("note.txt"), "outside\n").unwrap();
    std::os::unix::fs::symlink(&elsewhere, project.join("link")).unwrap();

    let mut server = StdioTestServer::spawn(temp, project);
    initialize(&mut server, json!({}));

    let result = call(
        &mut server,
        2,
        "read_file",
        json!({ "path": "link/note.txt" }),
    );
    assert!(
        is_error(&result),
        "a symlink out of the ceiling must refuse: {result}"
    );
    assert!(text(&result).contains("outside_root"), "{result}");
}

#[test]
fn nested_path_fields_resolve_against_dot() {
    let (temp, project) = StdioTestServer::prepare();
    let sub = project.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("a.txt"), "alpha\n").unwrap();
    fs::write(sub.join("b.txt"), "beta\n").unwrap();

    let mut server = StdioTestServer::spawn(temp, project.clone());
    initialize(&mut server, json!({}));
    let init = call(
        &mut server,
        2,
        "session_init",
        json!({ "id": "sub-work", "cwd": sub.to_string_lossy() }),
    );
    assert!(!is_error(&init), "session_init failed: {init}");

    // edits[].path — previously read raw against the process cwd.
    let edit = call(
        &mut server,
        3,
        "edit_files",
        json!({ "edits": [{ "path": "a.txt", "anchor": "alpha", "replacement": "ALPHA" }] }),
    );
    assert!(!is_error(&edit), "edit_files relative path failed: {edit}");
    assert_eq!(fs::read_to_string(sub.join("a.txt")).unwrap(), "ALPHA\n");

    // paths[] — previously read raw against the process cwd.
    let reads = call(&mut server, 4, "read_files", json!({ "paths": ["b.txt"] }));
    assert!(
        text(&reads).contains("beta"),
        "read_files relative path must resolve against ./: {reads}"
    );
}

#[test]
fn journal_lives_in_dot_not_a_walked_up_ancestor() {
    let (temp, project) = StdioTestServer::prepare();
    // A marker in an ancestor used to capture the journal (per-tool walk-up).
    fs::create_dir_all(temp.path().join(".git")).unwrap();
    fs::write(project.join("a.txt"), "alpha\n").unwrap();
    let ancestor_journal = temp.path().join(".ivaldi/journal.jsonl");

    let mut server = StdioTestServer::spawn(temp, project.clone());
    initialize(&mut server, json!({}));
    let edit = call(
        &mut server,
        2,
        "edit_file",
        json!({ "path": "a.txt", "anchor": "alpha", "replacement": "ALPHA" }),
    );
    assert!(!is_error(&edit), "edit failed: {edit}");

    assert!(
        project.join(".ivaldi/journal.jsonl").exists(),
        "the journal belongs in ./.ivaldi/"
    );
    assert!(
        !ancestor_journal.exists(),
        "no walk-up: an ancestor's marker must not capture the journal"
    );
}

#[test]
fn dot_outside_ivaldi_root_refuses() {
    let (temp, project) = StdioTestServer::prepare();
    let fence = temp.path().join("fence");
    fs::create_dir_all(&fence).unwrap();
    fs::write(project.join("a.txt"), "alpha\n").unwrap();

    let fence_str = fence.to_string_lossy().to_string();
    let env = HashMap::from([("IVALDI_ROOT", fence_str.as_str())]);
    let mut server = StdioTestServer::spawn_with_env(temp, project, env);
    initialize(&mut server, json!({}));

    let result = call(&mut server, 2, "read_file", json!({ "path": "a.txt" }));
    assert!(
        is_error(&result),
        "./ outside a set IVALDI_ROOT is a configuration error: {result}"
    );
    assert!(text(&result).contains("IVALDI_ROOT"), "{result}");
}

#[test]
fn ivaldi_root_list_admits_each_listed_tree() {
    let (temp, project) = StdioTestServer::prepare();
    let sibling = temp.path().join("sibling");
    fs::create_dir_all(&sibling).unwrap();
    fs::write(sibling.join("s.txt"), "sibling\n").unwrap();

    let list = format!("{}:{}", project.display(), sibling.display());
    let env = HashMap::from([("IVALDI_ROOT", list.as_str())]);
    let mut server = StdioTestServer::spawn_with_env(temp, project, env);
    initialize(&mut server, json!({}));

    let result = call(
        &mut server,
        2,
        "read_file",
        json!({ "path": "../sibling/s.txt" }),
    );
    assert!(
        !is_error(&result),
        "a listed IVALDI_ROOT tree is inside the ceiling: {result}"
    );
    assert!(text(&result).contains("sibling"), "{result}");
}
