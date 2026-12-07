//! Tier 2: trace_symbol callees are resolved honestly (`Command::new`
//! must not resolve to every unrelated `new`, and `limit` caps callees too).
//!
//! **TRUTH**: a qualified callee (`Command::new`, `self.save`) resolves only
//! to a definition whose enclosing scope matches the qualifier; a bare
//! callee that several definitions could be is marked `ambiguous` with the
//! candidate count and no definitions, never a list of strangers; and the
//! callee list is capped by `limit` like the references are.

use ivaldi_core::observe::{TraceSymbolArgs, trace_symbol};
use std::fs;
use tempfile::TempDir;

fn fixture() -> TempDir {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::write(
        root.join("command.rs"),
        "pub struct Command;\nimpl Command {\n    pub fn new() -> Self {\n        Command\n    }\n    pub fn arg(&self, _a: &str) -> &Self {\n        self\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("other.rs"),
        "pub struct Other;\nimpl Other {\n    pub fn new() -> Self {\n        Other\n    }\n    pub fn arg(&self, _a: u32) -> &Self {\n        self\n    }\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("run.rs"),
        "use crate::command::Command;\n\npub fn helper() -> u32 {\n    1\n}\n\npub fn run() {\n    let cmd = Command::new();\n    cmd.arg(\"-C\");\n    helper();\n}\n",
    )
    .unwrap();
    dir
}

fn args(root: &std::path::Path, name: &str, limit: usize) -> TraceSymbolArgs {
    TraceSymbolArgs {
        path: root.to_path_buf(),
        name: name.to_string(),
        hops: 1,
        depth: 5,
        respect_agentignore: false,
        limit,
        offset: 0,
    }
}

#[tokio::test]
async fn qualified_callee_resolves_to_the_matching_scope_only() {
    let dir = fixture();
    let r = trace_symbol(args(dir.path(), "run", 0)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let t = r.content.unwrap();
    let new = t
        .callees
        .iter()
        .find(|c| c.name == "Command::new")
        .expect("Command::new is a callee of run");
    assert_eq!(
        new.definitions.len(),
        1,
        "only the `new` inside `impl Command`: {:?}",
        new.definitions
    );
    assert_eq!(new.definitions[0].file, "command.rs");
    assert!(!new.ambiguous, "{new:?}");
}

#[tokio::test]
async fn receiver_call_with_several_candidates_is_marked_ambiguous() {
    let dir = fixture();
    let r = trace_symbol(args(dir.path(), "run", 0)).await;
    let t = r.content.unwrap();
    let arg = t
        .callees
        .iter()
        .find(|c| c.name.ends_with("arg"))
        .expect("cmd.arg is a callee of run");
    assert!(
        arg.ambiguous,
        "two `arg` methods, no type information: {arg:?}"
    );
    assert_eq!(arg.candidates, 2);
    assert!(
        arg.definitions.is_empty(),
        "an ambiguous callee lists no strangers: {:?}",
        arg.definitions
    );
}

#[tokio::test]
async fn bare_callee_with_one_definition_resolves() {
    let dir = fixture();
    let r = trace_symbol(args(dir.path(), "run", 0)).await;
    let t = r.content.unwrap();
    let helper = t.callees.iter().find(|c| c.name == "helper").unwrap();
    assert_eq!(helper.definitions.len(), 1);
    assert!(!helper.ambiguous);
}

#[tokio::test]
async fn limit_caps_callees_too() {
    let dir = fixture();
    let r = trace_symbol(args(dir.path(), "run", 1)).await;
    assert!(!r.is_error, "{:?}", r.error);
    let t = r.content.unwrap();
    assert!(
        t.callees.len() <= 1,
        "callees capped by limit: {:?}",
        t.callees
    );
    let msgs: Vec<String> = r.advisory.iter().map(|a| a.content.to_string()).collect();
    assert!(
        msgs.iter()
            .any(|m| m.contains("allees") && m.contains("truncated")),
        "{msgs:?}"
    );
}
