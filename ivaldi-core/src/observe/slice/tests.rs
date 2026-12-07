use super::*;

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let src = dir.path().join("src");
    std::fs::create_dir(&src).expect("mkdir src");
    std::fs::write(
        src.join("main.rs"),
        "pub fn alpha() -> u32 { 1 }\n\npub struct Beta {\n    pub x: u32,\n}\n\nfn hidden() {}\n",
    )
    .expect("write main.rs");
    std::fs::write(
        dir.path().join("README.md"),
        "# Title\n\n- item one\n- item two\n\n```rust\nfn demo() {}\n```\n",
    )
    .expect("write README.md");
    std::fs::write(dir.path().join("data.xyz"), "not parseable").expect("write data.xyz");
    dir
}

#[tokio::test(flavor = "multi_thread")]
async fn test_unknown_lens_is_refused() {
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["kaleidoscope".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(response.is_error);
    let msg = format!("{:?}", response.error);
    assert!(msg.contains("kaleidoscope"), "names the bad lens: {msg}");
    assert!(msg.contains("tree"), "lists valid lenses: {msg}");
}

#[tokio::test(flavor = "multi_thread")]
async fn test_tree_lens_annotates_and_skips() {
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["tree".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = response.content.expect("content");
    let tree = content.get("tree").expect("tree lens present");

    // src/main.rs carries a real AST summary from the shared parse.
    let src = tree["children"]
        .as_array()
        .expect("children")
        .iter()
        .find(|c| c["name"] == "src")
        .expect("src dir in tree");
    let main_rs = src["children"]
        .as_array()
        .expect("src children")
        .iter()
        .find(|c| c["name"] == "main.rs")
        .expect("main.rs in tree");
    assert_eq!(main_rs["ast"]["functions"], 2, "vecq counted fns");
    assert_eq!(main_rs["ast"]["structs"], 1);

    // Unknown file type: ast null + reason, never a regex guess.
    let xyz = tree["children"]
        .as_array()
        .expect("children")
        .iter()
        .find(|c| c["name"] == "data.xyz")
        .expect("data.xyz in tree");
    assert!(xyz["ast"].is_null());
    assert_eq!(xyz["reason"], "unsupported");

    let advisory_text = format!("{:?}", response.advisory);
    assert!(
        advisory_text.contains("Scanned 3 files"),
        "scan advisory: {advisory_text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_slice_composition_with_limit() {
    // The queue's tier2_slice_composition criterion: [tree, docs] + limit
    // returns annotated tree + undocumented_pubs + Scanned/Returned advisory
    // + truncation warning at the limit.
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["tree".into(), "docs".into()],
        limit: 1,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = response.content.expect("content");
    assert!(content.get("tree").is_some());

    let undoc = content["docs"]["undocumented_pubs"]
        .as_array()
        .expect("undocumented_pubs");
    assert_eq!(undoc.len(), 1, "limit applied: {undoc:?}");
    // alpha and Beta are both pub + undocumented; limit 1 keeps only one.
    let markdown = content["docs"]["markdown"].as_array().expect("markdown");
    let readme = markdown
        .iter()
        .find(|m| m["file"] == "README.md")
        .expect("README summarized");
    assert_eq!(readme["headers"], 1);
    assert_eq!(readme["code_blocks"], 1);

    let advisory_text = format!("{:?}", response.advisory);
    assert!(advisory_text.contains("Returned"), "{advisory_text}");
    assert!(
        advisory_text.contains("truncated"),
        "truncation warning at the limit: {advisory_text}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_structural_elements_are_addressable() {
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["structural".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = response.content.expect("content");
    let elements = content["structural"].as_array().expect("structural");
    let alpha = elements
        .iter()
        .find(|e| e["name"] == "alpha")
        .expect("alpha found");
    assert_eq!(alpha["file"], "src/main.rs");
    assert_eq!(alpha["element_type"], "function");

    // Verify addressability: line_start/line_end reproduce the source text.
    let start = alpha["line_start"].as_u64().expect("line_start") as usize;
    let end = alpha["line_end"].as_u64().expect("line_end") as usize;
    let source = std::fs::read_to_string(dir.path().join("src/main.rs")).expect("read");
    let span: Vec<&str> = source
        .lines()
        .skip(start.saturating_sub(1))
        .take(end + 1 - start)
        .collect();
    assert!(
        span.join("\n").contains("pub fn alpha"),
        "span {start}..{end} reproduces the declaration: {span:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_shape_lens_histograms() {
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["shape".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = response.content.expect("content");
    let shape = &content["shape"];
    assert!(shape["by_language"].is_object());
    assert!(
        shape["by_language"].get("unknown").is_some(),
        "unknown bucket exists for data.xyz: {shape}"
    );
    let largest = shape["largest"].as_array().expect("largest");
    assert!(!largest.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_churn_lens_degrades_without_git() {
    // tempdir is not a git repo: lens must explain, not fail.
    let dir = fixture();
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["churn".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let content = response.content.expect("content");
    assert_eq!(content["churn"]["available"], false);
    assert!(content["churn"]["reason"].is_string());
}

#[tokio::test(flavor = "multi_thread")]
async fn test_missing_path_is_refused() {
    let response = slice_codebase(SliceCodebaseArgs {
        path: std::path::PathBuf::from("/nonexistent/ivaldi/slice/fixture"),
        depth: 5,
        lenses: vec!["tree".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(response.is_error);
}

#[tokio::test(flavor = "multi_thread")]
async fn test_dependency_lens_graph_and_entry_points() {
    let dir = fixture();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("write Cargo.toml");
    let response = slice_codebase(SliceCodebaseArgs {
        path: dir.path().to_path_buf(),
        depth: 5,
        lenses: vec!["dependency".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let dep = &response.content.expect("content")["dependency"];
    assert_eq!(dep["available"], true, "{dep}");
    assert!(dep["graph"].is_object() || dep["graph"].is_array(), "{dep}");
    assert!(dep["mermaid"].is_string());
    let entries = dep["entry_points"].as_array().expect("entry_points");
    assert!(
        entries
            .iter()
            .any(|e| e["entry"] == "src/main.rs" && e["manifest"] == "Cargo.toml"),
        "conventional entry detected: {entries:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn test_churn_lens_on_real_repo() {
    let dir = fixture();
    let root = dir.path();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .output()
            .expect("git");
        assert!(out.status.success(), "{args:?}: {:?}", out);
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-qm", "one"]);
    std::fs::write(root.join("README.md"), "# Title\n\nmore\n").expect("write");
    git(&["add", "-A"]);
    git(&["commit", "-qm", "two"]);

    let response = slice_codebase(SliceCodebaseArgs {
        path: root.to_path_buf(),
        depth: 5,
        lenses: vec!["churn".into()],
        limit: 0,
        offset: 0,
        respect_agentignore: false,
        enable_usages: false,
    })
    .await;
    assert!(!response.is_error, "{:?}", response.error);
    let churn = &response.content.expect("content")["churn"];
    assert_eq!(churn["available"], true, "{churn}");
    assert_eq!(churn["commits_scanned"], 2);
    let hotspots = churn["hotspots"].as_array().expect("hotspots");
    let readme = hotspots
        .iter()
        .find(|h| h["file"] == "README.md")
        .expect("README in hotspots");
    assert_eq!(readme["commits"], 2, "{readme}");
    assert_eq!(readme["authors"], 1);
    assert!(readme["age_days"].is_number());
}
