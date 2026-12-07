//! Tier 1: CLI smoke — the human-facing binary works end-to-end.
//!
//! Also the coverage anchor for ivaldi-cli: the binary exits cleanly here,
//! so cargo-llvm-cov measures main.rs/output.rs (the python tiers run
//! outside the Rust coverage harness).

use std::process::Command;
use tempfile::tempdir;

fn ivaldi(dir: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ivaldi"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("spawn ivaldi")
}

#[test]
fn test_write_read_edit_undo_roundtrip() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();

    // Write
    let out = ivaldi(root, &["write", "note.txt", "alpha beta\n", "--force"]);
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).expect("read"),
        "alpha beta\n"
    );

    // Read (json mode exercises the IvaldiResponse printer)
    let out = ivaldi(root, &["--json", "read", "note.txt"]);
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("alpha beta"), "{stdout}");

    // Edit via anchor
    let out = ivaldi(
        root,
        &["edit", "note.txt", "--anchor", "alpha", "-r", "gamma"],
    );
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).expect("read"),
        "gamma beta\n"
    );

    // Undo restores the pre-edit content
    let out = ivaldi(root, &["undo"]);
    assert!(out.status.success(), "{:?}", out);
    assert_eq!(
        std::fs::read_to_string(root.join("note.txt")).expect("read"),
        "alpha beta\n"
    );
}

#[test]
fn test_find_and_list() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    std::fs::write(root.join("one.rs"), "fn main() {}\n").expect("write");
    std::fs::create_dir(root.join("sub")).expect("mkdir");
    std::fs::write(root.join("sub/two.rs"), "fn two() {}\n").expect("write");

    let out = ivaldi(root, &["find", ".", "*.rs"]);
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("one.rs"), "{stdout}");

    let out = ivaldi(root, &["list", "."]);
    assert!(out.status.success(), "{:?}", out);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("sub"), "{stdout}");
}

#[test]
fn test_edit_refusal_reports_error() {
    let dir = tempdir().expect("tempdir");
    let root = dir.path();
    std::fs::write(root.join("f.txt"), "content\n").expect("write");

    let out = ivaldi(
        root,
        &[
            "--json",
            "edit",
            "f.txt",
            "--anchor",
            "absent text",
            "-r",
            "x",
        ],
    );
    // CLI reports the refusal in the response body (exit code policy is
    // its own contract; the response must carry the error).
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stdout.contains("Anchor") || stderr.contains("Anchor") || stdout.contains("error"),
        "refusal visible: stdout={stdout} stderr={stderr}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("f.txt")).expect("read"),
        "content\n"
    );
}
