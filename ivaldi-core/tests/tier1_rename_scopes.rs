//! Tier 1: rename_symbol scopes.
//!
//! **TRUTH**: with `scope` omitted the rename is file scope — definition
//! AND every reference in that one file; a file that only calls the symbol
//! is renamed too; `directory` and `project` rename every file the trace
//! walk finds, all or none, each file undoable; a directory with `file`
//! scope is a structured refusal, never an IO error; string literals
//! survive in every file.

use ivaldi_core::mutate::{Mutator, RenameScope, RenameSymbolArgs};
use ivaldi_core::undo::{Journal, Undoer};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

const A_RS: &str = "pub fn target() -> u32 {\n    1\n}\n\npub fn caller_a() -> u32 {\n    let s = \"target string\";\n    target() + s.len() as u32\n}\n";
const B_RS: &str = "use crate::a::target;\n\npub fn caller_b() -> u32 {\n    target() + 2\n}\n";
const C_RS: &str = "pub fn caller_c() -> u32 {\n    crate::a::target() + 3\n}\n";
const README: &str = "# Notes\n\nThe target function is documented here.\n";

fn project() -> (TempDir, Journal) {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::write(root.join("a.rs"), A_RS).unwrap();
    fs::write(root.join("b.rs"), B_RS).unwrap();
    fs::write(root.join("sub/c.rs"), C_RS).unwrap();
    fs::write(root.join("README.md"), README).unwrap();
    let journal = Journal::open(root.join(".ivaldi/journal.jsonl")).unwrap();
    (dir, journal)
}

fn args(path: &Path, scope: Option<RenameScope>) -> RenameSymbolArgs {
    RenameSymbolArgs {
        path: path.to_string_lossy().to_string(),
        old_name: "target".into(),
        new_name: "objective".into(),
        symbol_type: None,
        scope,
    }
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

#[tokio::test]
async fn omitted_scope_is_file_scope_and_renames_references_too() {
    let (dir, journal) = project();
    let root = dir.path();
    let r = Mutator::rename_symbol(root, args(&root.join("a.rs"), None), &journal).await;
    assert!(!r.is_error, "{:?}", r.error);
    let result = r.content.unwrap();
    assert_eq!(result.files_modified, 1);
    assert_eq!(
        result.symbols_renamed, 2,
        "definition + the call in caller_a"
    );
    assert_eq!(result.scope, RenameScope::File);
    let a = read(root, "a.rs");
    assert!(a.contains("pub fn objective()"), "{a}");
    assert!(a.contains("objective() + s.len()"), "the call site: {a}");
    assert!(
        a.contains("\"target string\""),
        "string literal survives: {a}"
    );
    assert_eq!(
        read(root, "b.rs"),
        B_RS,
        "other files untouched in file scope"
    );
}

#[tokio::test]
async fn file_scope_on_a_caller_only_file_renames_import_and_call() {
    let (dir, journal) = project();
    let root = dir.path();
    let r = Mutator::rename_symbol(
        root,
        args(&root.join("b.rs"), Some(RenameScope::File)),
        &journal,
    )
    .await;
    assert!(
        !r.is_error,
        "a file with no definition is still renamed: {:?}",
        r.error
    );
    let b = read(root, "b.rs");
    assert!(b.contains("use crate::a::objective;"), "{b}");
    assert!(b.contains("objective() + 2"), "{b}");
    assert_eq!(r.content.unwrap().symbols_renamed, 2);
}

#[tokio::test]
async fn directory_scope_renames_every_file_under_the_directory() {
    let (dir, journal) = project();
    let root = dir.path();
    let r = Mutator::rename_symbol(
        root,
        args(&root.join("a.rs"), Some(RenameScope::Directory)),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    let result = r.content.unwrap();
    assert_eq!(result.files_modified, 3, "{:?}", result.files);
    assert_eq!(
        result.symbols_renamed, 5,
        "def + call in a, import + call in b, call in sub/c"
    );
    assert!(read(root, "a.rs").contains("pub fn objective()"));
    assert!(read(root, "b.rs").contains("objective() + 2"));
    assert!(read(root, "sub/c.rs").contains("crate::a::objective()"));
    assert_eq!(
        read(root, "README.md"),
        README,
        "Markdown is never a rename target"
    );
}

#[tokio::test]
async fn project_scope_from_a_directory_path_and_undo_restores_each_file() {
    let (dir, journal) = project();
    let root = dir.path();
    let r = Mutator::rename_symbol(root, args(root, Some(RenameScope::Project)), &journal).await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(r.content.as_ref().unwrap().files_modified, 3);
    for _ in 0..3 {
        let u = Undoer::undo_last(root, &journal);
        assert!(!u.is_error, "{:?}", u.error);
    }
    assert_eq!(read(root, "a.rs"), A_RS);
    assert_eq!(read(root, "b.rs"), B_RS);
    assert_eq!(read(root, "sub/c.rs"), C_RS);
}

#[tokio::test]
async fn a_directory_with_file_scope_is_a_structured_refusal() {
    let (dir, journal) = project();
    let root = dir.path();
    let r = Mutator::rename_symbol(root, args(root, Some(RenameScope::File)), &journal).await;
    assert!(r.is_error);
    let err = r.error.unwrap();
    assert_eq!(err.code, "invalid_arg", "{}", err.message);
    assert!(err.message.contains("directory"), "{}", err.message);
    assert_eq!(read(root, "a.rs"), A_RS, "nothing written");
}

#[tokio::test]
async fn a_missing_symbol_is_a_query_error_without_scope_advice() {
    let (dir, journal) = project();
    let root = dir.path();
    let mut a = args(&root.join("b.rs"), None);
    a.old_name = "nothing_here".into();
    let r = Mutator::rename_symbol(root, a, &journal).await;
    assert!(r.is_error);
    let err = r.error.unwrap();
    assert_eq!(err.code, "query_error");
    assert!(
        !format!("{:?}", r.advisory).contains("scope='file'"),
        "no self-referential advice: {:?}",
        r.advisory
    );
}

#[tokio::test]
async fn an_unknown_scope_string_is_refused_at_the_boundary() {
    let err = serde_json::from_value::<RenameSymbolArgs>(serde_json::json!({
        "path": "a.rs", "old_name": "a", "new_name": "b", "scope": "everywhere"
    }))
    .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("file") && msg.contains("directory") && msg.contains("project"),
        "{msg}"
    );
}

#[tokio::test]
async fn symbol_type_is_checked_not_silently_ignored() {
    let (dir, journal) = project();
    let root = dir.path();
    let mut a = args(&root.join("a.rs"), None);
    a.symbol_type = Some("struct".into());
    let r = Mutator::rename_symbol(root, a, &journal).await;
    assert!(r.is_error, "no struct named target: {:?}", r.content);
    assert_eq!(r.error.unwrap().code, "query_error");
    assert_eq!(read(root, "a.rs"), A_RS);
}

#[tokio::test]
async fn a_failing_write_rolls_the_batch_back() {
    let (dir, journal) = project();
    let root = dir.path();
    // sub/c.rs becomes unwritable: replace it with a directory of the same
    // name after planning cannot be done from outside, so make the file's
    // parent read-only instead (the write goes through a temp file there).
    let sub = root.join("sub");
    let mut perms = fs::metadata(&sub).unwrap().permissions();
    use std::os::unix::fs::PermissionsExt;
    perms.set_mode(0o555);
    fs::set_permissions(&sub, perms).unwrap();
    let r = Mutator::rename_symbol(root, args(root, Some(RenameScope::Project)), &journal).await;
    let mut restore = fs::metadata(&sub).unwrap().permissions();
    restore.set_mode(0o755);
    fs::set_permissions(&sub, restore).unwrap();
    if nix_is_root() {
        return; // root ignores directory modes; the rollback cannot be provoked
    }
    assert!(r.is_error, "{:?}", r.content);
    assert_eq!(r.error.as_ref().unwrap().code, "transaction_failed");
    assert_eq!(read(root, "a.rs"), A_RS, "rolled back");
    assert_eq!(read(root, "b.rs"), B_RS, "rolled back");
    assert_eq!(read(root, "sub/c.rs"), C_RS);
}

fn nix_is_root() -> bool {
    std::env::var("USER").map(|u| u == "root").unwrap_or(false)
}
