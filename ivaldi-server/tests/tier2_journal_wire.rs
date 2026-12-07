//! Tier 2: the event journal over the wire — every write and every command
//! is one journal line; ignored files are journaled without a copy; the
//! state dir ignores itself.
//!
//! **TRUTH**: `run_command` leaves an `exec` event with the command, its
//! arguments, the description and the exit code, and does not make `undo`
//! think there is something to undo; `write_file` into a git-ignored
//! directory leaves an `update`/`create` event with a skipped snapshot and
//! no file under `.ivaldi/backups/`; `.ivaldi/.gitignore` is `*`, so
//! `git status` never shows ivaldi's state.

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

fn journal_lines(root: &std::path::Path) -> Vec<Value> {
    fs::read_to_string(root.join(".ivaldi/journal.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn commands_are_events_and_ignored_writes_are_not_copied() {
    let (temp, root) = StdioTestServer::prepare();
    let repo = git2::Repository::init(&root).unwrap();
    fs::write(root.join(".gitignore"), "secrets/\n").unwrap();
    let mut server = StdioTestServer::spawn(temp, root.clone());
    server.initialize();

    let r = call(
        &mut server,
        2,
        "run_command",
        json!({ "command": "echo", "args": ["hi"], "description": "say hi for the journal test" }),
    );
    assert_eq!(r.pointer("/result/isError"), Some(&json!(false)), "{r}");
    let lines = journal_lines(&root);
    assert_eq!(lines.len(), 1, "one event per command: {lines:?}");
    let exec = &lines[0];
    assert_eq!(exec["action"], "exec");
    assert_eq!(exec["tool"], "run_command");
    assert_eq!(exec["params"]["command"], "echo");
    assert_eq!(exec["params"]["args"], json!(["hi"]));
    assert_eq!(exec["params"]["description"], "say hi for the journal test");
    assert_eq!(exec["params"]["exit_code"], 0);

    // A command is not a file operation: nothing to undo.
    let u = call(&mut server, 3, "undo", json!({}));
    assert_eq!(u.pointer("/result/isError"), Some(&json!(true)), "{u}");
    assert!(u.to_string().contains("Nothing to undo"), "{u}");

    fs::create_dir_all(root.join("secrets")).unwrap();
    let w = call(
        &mut server,
        4,
        "write_file",
        json!({ "path": "secrets/k.txt", "content": "token=1\n" }),
    );
    assert_eq!(w.pointer("/result/isError"), Some(&json!(false)), "{w}");
    assert!(w.to_string().contains("snapshot_skipped"), "{w}");
    let lines = journal_lines(&root);
    assert_eq!(
        lines.len(),
        2,
        "the exec event and the create; a refused undo writes nothing: {lines:?}"
    );
    let create = lines.last().unwrap();
    assert_eq!(create["action"], "create");
    assert_eq!(
        create["snapshot"]["skipped"]["reason"], "git_ignored",
        "{create}"
    );
    assert_eq!(create["redacted"], true);
    assert!(
        create["params"]["content"]["sha256"].is_string(),
        "{create}"
    );
    let backups: Vec<_> = fs::read_dir(root.join(".ivaldi/backups"))
        .map(|d| d.filter_map(|e| e.ok()).collect())
        .unwrap_or_default();
    assert!(backups.is_empty(), "no copy of an ignored file");

    assert_eq!(
        fs::read_to_string(root.join(".ivaldi/.gitignore")).unwrap(),
        "*\n"
    );
    assert!(repo.is_path_ignored(".ivaldi/journal.jsonl").unwrap());
    let mut opts = git2::StatusOptions::new();
    opts.include_untracked(true).include_ignored(false);
    let statuses = repo.statuses(Some(&mut opts)).unwrap();
    assert!(
        statuses
            .iter()
            .all(|s| !s.path().unwrap_or("").starts_with(".ivaldi")),
        "git status must not list .ivaldi"
    );
}
