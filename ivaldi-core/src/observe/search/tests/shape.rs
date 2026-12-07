//! What a search_code result carries, and which files it walks: friendly
//! mode locates elements; `calls` is the callee names — live use showed
//! zero-match results needed to say what was not searched.

use super::*;

const SRC: &str = "fn alpha() -> u32 {\n    1\n}\n\nfn beta() -> u32 {\n    let s = \"hello\";\n    alpha() + s.len() as u32\n}\n";

/// L-8: friendly mode locates elements; `calls` is the callee names — not
/// vecq's call objects whose `args` repeat the body, and there is no
/// `strings[]`. Live use: 2 functions came back as ~9 KB, ~6 KB of it calls/strings.
#[tokio::test]
async fn friendly_results_carry_callee_names_and_no_strings() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("lib.rs");
    std::fs::write(&f, SRC).unwrap();
    let mut args = friendly(f, "functions");
    args.name_pattern = Some("^beta$".into());
    let r = search_code(args).await;
    let results = r.content.unwrap();
    let beta = &results[0];
    assert_eq!(beta["name"], "beta");
    assert_eq!(
        beta["calls"],
        serde_json::json!(["alpha", "s.len"]),
        "{beta}"
    );
    assert!(beta.get("strings").is_none(), "{beta}");
}

/// Power mode returns exactly what the query selects, call objects included.
#[tokio::test]
async fn power_mode_keeps_the_full_call_objects() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("lib.rs");
    std::fs::write(&f, SRC).unwrap();
    let mut args = friendly(f, "functions");
    args.category = None;
    args.query = Some(".functions[] | select(.name == \"beta\") | .calls".into());
    let results = search_code(args).await.content.unwrap();
    assert!(results[0][0].get("callee").is_some(), "{results}");
}

/// Power mode runs the agent's jq per file. Over a mixed directory a
/// Markdown file has no `structs`, and `.[] | .structs[] | …` over the whole
/// slurped array aborted the call with a null error; now the file is
/// skipped and counted, and the results come from the files that match.
#[tokio::test]
async fn power_mode_over_a_mixed_directory_skips_files_without_the_elements() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("a.rs"),
        "pub struct Visible;\nstruct Hidden;\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("README.md"), "# Title\n\ntext\n").unwrap();
    std::fs::write(dir.path().join("cfg.toml"), "[a]\nb = 1\n").unwrap();
    let mut args = friendly(dir.path().to_path_buf(), "structs");
    args.category = None;
    args.query = Some(".structs[] | select(.attributes.visibility == \"pub\")".into());
    let r = search_code(args).await;
    assert!(!r.is_error, "{:?}", r.error);
    let results = r.content.unwrap();
    assert_eq!(results.as_array().unwrap().len(), 1, "{results}");
    assert_eq!(results[0]["name"], "Visible");
    let advisories = format!("{:?}", r.advisory);
    assert!(
        advisories.contains("README.md") || advisories.contains("2 of 3"),
        "the skipped files are counted: {advisories}"
    );
}

/// A query that fails on every file is still a loud query error.
#[tokio::test]
async fn power_mode_query_wrong_everywhere_is_a_query_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a.rs"), "fn a() {}\n").unwrap();
    let mut args = friendly(dir.path().to_path_buf(), "functions");
    args.category = None;
    args.query = Some(".nonsense[] | .name".into());
    let r = search_code(args).await;
    assert!(r.is_error, "{:?}", r.content);
    assert_eq!(r.error.unwrap().code, "query_error");
}

/// L-15: search_code walks like every other directory tool — `.gitignore` is
/// not applied (its description says opt-in; nothing opted in). A
/// `**/docs/**/` rule in this very repo hid every docs subdirectory.
#[tokio::test]
async fn a_gitignored_file_is_still_searched() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::write(dir.path().join(".gitignore"), "ignored.rs\n").unwrap();
    std::fs::write(dir.path().join("ignored.rs"), "fn hidden_by_git() {}\n").unwrap();
    let mut args = friendly(dir.path().to_path_buf(), "functions");
    args.depth = 2;
    let results = search_code(args).await.content.unwrap();
    assert!(
        results
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "hidden_by_git"),
        "{results}"
    );
}
