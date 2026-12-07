//! Tier 2: search_text — grep that honours `.agentignore`.
//!
//! **TRUTH**: a literal-string search over a directory never returns the
//! files `.agentignore` excludes (unless asked), never dumps a binary, and
//! reports every match with its line and a numbered context window.

use ivaldi_core::observe::{SearchTextArgs, search_text};
use std::fs;
use tempfile::tempdir;

fn args(path: std::path::PathBuf, pattern: &str) -> SearchTextArgs {
    SearchTextArgs {
        path,
        pattern: pattern.to_string(),
        ignore_case: false,
        context_lines: 1,
        depth: 5,
        glob: None,
        respect_agentignore: true,
        limit: 0,
        offset: 0,
    }
}

fn project(dir: &tempfile::TempDir) {
    fs::write(dir.path().join(".agentignore"), "target/\nvendor/\n").unwrap();
    fs::create_dir_all(dir.path().join("src")).unwrap();
    fs::create_dir_all(dir.path().join("target")).unwrap();
    fs::create_dir_all(dir.path().join("vendor")).unwrap();
    fs::create_dir_all(dir.path().join(".hidden")).unwrap();
    fs::write(
        dir.path().join("src/lib.rs"),
        "fn a() {\n    // TODO(daryl): fix\n    1\n}\nfn b() { 2 } // TODO(daryl): later\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("target/out.rs"),
        "// TODO(daryl): generated noise\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("vendor/dep.rs"),
        "// TODO(daryl): vendored noise\n",
    )
    .unwrap();
    fs::write(dir.path().join(".hidden/x.rs"), "// TODO(daryl): hidden\n").unwrap();
    fs::write(dir.path().join("src/blob.bin"), b"TODO(daryl)\0binary").unwrap();
}

#[tokio::test]
async fn agentignore_hidden_and_binary_never_reach_the_agent() {
    let dir = tempdir().unwrap();
    project(&dir);
    let r = search_text(args(dir.path().to_path_buf(), r"TODO\(daryl\)")).await;
    assert!(!r.is_error, "{:?}", r.error);
    let hits = r.content.unwrap();
    let files: Vec<&str> = hits.files.iter().map(|f| f.file.as_str()).collect();
    assert_eq!(files, ["src/lib.rs"], "{files:?}");
    assert_eq!(hits.match_count(), 2);
    let first = &hits.files[0].matches[0];
    assert_eq!(first.line, 2);
    assert_eq!(first.text, "    // TODO(daryl): fix");
    assert_eq!(
        first.context,
        vec![
            "     1 | fn a() {".to_string(),
            ">    2 |     // TODO(daryl): fix".to_string(),
            "     3 |     1".to_string(),
        ]
    );
    assert!(
        hits.skipped
            .iter()
            .any(|s| s.contains("blob.bin") && s.contains("binary"))
    );
    let text = format!("{:?}", r.advisory);
    assert!(text.contains("2 matches in 1 files"), "{text}");
}

#[tokio::test]
async fn bypass_lists_the_ignored_files_but_still_not_hidden_ones() {
    let dir = tempdir().unwrap();
    project(&dir);
    let r = search_text(SearchTextArgs {
        respect_agentignore: false,
        ..args(dir.path().to_path_buf(), "TODO")
    })
    .await;
    let hits = r.content.unwrap();
    let mut files: Vec<&str> = hits.files.iter().map(|f| f.file.as_str()).collect();
    files.sort();
    assert_eq!(
        files,
        ["src/lib.rs", "target/out.rs", "vendor/dep.rs"],
        "{files:?}"
    );
}

#[tokio::test]
async fn glob_case_limit_offset_and_single_file() {
    let dir = tempdir().unwrap();
    project(&dir);
    fs::write(dir.path().join("src/notes.md"), "todo: md\n").unwrap();
    let r = search_text(SearchTextArgs {
        ignore_case: true,
        glob: Some("*.md".into()),
        ..args(dir.path().to_path_buf(), "TODO")
    })
    .await;
    let hits = r.content.unwrap();
    assert_eq!(hits.files.len(), 1);
    assert_eq!(hits.files[0].file, "src/notes.md");

    let r = search_text(SearchTextArgs {
        limit: 1,
        offset: 1,
        ..args(dir.path().to_path_buf(), "TODO")
    })
    .await;
    let hits = r.content.unwrap();
    assert_eq!(hits.match_count(), 1);
    assert_eq!(hits.files[0].matches[0].line, 5);

    let r = search_text(args(dir.path().join("src/lib.rs"), "fn b")).await;
    let hits = r.content.unwrap();
    assert_eq!(hits.files_scanned, 1);
    assert_eq!(hits.files[0].file, "lib.rs");
}

#[tokio::test]
async fn bad_regex_and_missing_path_are_refused() {
    let dir = tempdir().unwrap();
    let r = search_text(args(dir.path().to_path_buf(), "(unclosed")).await;
    assert!(r.is_error);
    assert!(format!("{:?}", r.error).contains("regex"));
    let r = search_text(args(dir.path().join("nope"), "x")).await;
    assert!(r.is_error);
}

/// With `.agentignore` on, a search that finds nothing used to say only
/// "0 matches" — the agent concludes the string is absent when it may sit
/// in an ignored file. Now the zero-match result says what was not searched.
#[tokio::test]
async fn zero_matches_under_an_agentignore_say_ignored_files_were_not_searched() {
    let dir = tempdir().unwrap();
    project(&dir);
    let r = search_text(args(dir.path().to_path_buf(), "generated noise")).await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(r.content.as_ref().unwrap().match_count(), 0);
    let text = format!("{:?}", r.advisory);
    assert!(text.contains("respect_agentignore"), "no hint: {text}");

    // Bypassed, the match is found and no hint is needed.
    let mut a = args(dir.path().to_path_buf(), "generated noise");
    a.respect_agentignore = false;
    let r = search_text(a).await;
    assert_eq!(r.content.as_ref().unwrap().match_count(), 1);
    assert!(!format!("{:?}", r.advisory).contains("were not searched"));
}
