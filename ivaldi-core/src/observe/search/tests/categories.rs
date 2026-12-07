//! Every friendly category names a key vecq emits, and the category list is
//! the docs' list.

use super::super::*;
use super::friendly;
use std::env;

/// Every friendly category names a key vecq emits: each one returns the
/// element a fixture contains(`paragraphs`, `images` and
/// `comments` were dead reads for two releases).
#[tokio::test]
async fn test_every_category_returns_what_a_fixture_contains() {
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }
    let dir = tempfile::tempdir().unwrap();
    let md = dir.path().join("doc.md");
    std::fs::write(
        &md,
        "# T\n\nA paragraph.\n\n- item\n\n```rust\nfn x() {}\n```\n\n| h |\n|---|\n| c |\n\n[l](http://x) ![i](i.png)\n",
    )
    .unwrap();
    let py = dir.path().join("m.py");
    std::fs::write(
        &py,
        "import os\n\nX = 5\n\ndef f():\n    return os.getcwd()\n\nclass K:\n    pass\n\nif X:\n    f()\n",
    )
    .unwrap();
    let rs = dir.path().join("l.rs");
    std::fs::write(
        &rs,
        "struct S;\nenum E { A }\ntrait T {}\nimpl S {}\nconst C: u8 = 1;\nfn f() {}\n",
    )
    .unwrap();
    let json = dir.path().join("c.json");
    std::fs::write(&json, "{\"a\": 1, \"b\": {\"c\": 2}}\n").unwrap();
    let toml = dir.path().join("c.toml");
    std::fs::write(&toml, "[t]\nk = 1\n").unwrap();
    let cpp = dir.path().join("n.cpp");
    std::fs::write(&cpp, "namespace n { class K {}; }\n").unwrap();
    let go = dir.path().join("i.go");
    std::fs::write(&go, "package p\n\ntype I interface { M() }\n").unwrap();

    let expect = [
        ("functions", &py),
        ("classes", &py),
        ("imports", &py),
        ("variables", &py),
        ("module", &py),
        ("blocks", &py),
        ("structs", &rs),
        ("enums", &rs),
        ("traits", &rs),
        ("implementations", &rs),
        ("interfaces", &go),
        ("namespaces", &cpp),
        ("pairs", &json),
        ("objects", &json),
        ("tables", &toml),
        ("entries", &toml),
        ("headers", &md),
        ("list_items", &md),
        ("lists", &md),
        ("code_blocks", &md),
        ("paragraphs", &md),
        ("links", &md),
        ("images", &md),
    ];
    let names = category_names();
    assert_eq!(expect.len(), names.len(), "every category is exercised");
    for (category, path) in expect {
        assert!(names.contains(&category), "{category} is a category");
        let response = search_code(friendly((*path).clone(), category)).await;
        assert!(!response.is_error, "{category}: {:?}", response.error);
        let arr = response.content.unwrap();
        let arr = arr.as_array().unwrap();
        assert!(!arr.is_empty(), "{category} returned nothing");
        let rendered = serde_json::to_string(arr).unwrap();
        assert!(
            !rendered.contains("\"source\":") && !rendered.contains("\"start\":"),
            "{category}: byte offsets leaked to the agent: {rendered}"
        );
    }
}

/// `comments` is not a key vecq emits; refusing it lists the real ones.
#[tokio::test]
async fn test_comments_category_is_refused_with_the_real_keys() {
    let dir = tempfile::tempdir().unwrap();
    let rs = dir.path().join("l.rs");
    std::fs::write(&rs, "// TODO\nfn a() {}\n").unwrap();
    let response = search_code(friendly(rs, "comments")).await;
    assert!(response.is_error);
    let msg = format!("{:?}", response.error);
    assert!(
        msg.contains("paragraphs") && msg.contains("variables"),
        "{msg}"
    );
}

/// The category list is the docs' list: the generated manual and AGENTS.md
/// name every category and no dead one.
#[test]
fn test_categories_match_the_public_docs() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let manual: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("docs/MAN_AGENT.json")).unwrap())
            .unwrap();
    let search = manual["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "search_code")
        .expect("search_code in the manual");
    let category_doc = search["inputSchema"]["properties"]["category"]["description"]
        .as_str()
        .unwrap();
    let agents = std::fs::read_to_string(root.join("docs/AGENTS.md")).unwrap();
    for name in category_names() {
        assert!(
            category_doc.contains(&format!("\"{name}\"")),
            "search_code `category` doc lacks {name}"
        );
        assert!(
            agents.contains(&format!("`{name}`")),
            "AGENTS.md lacks category {name}"
        );
    }
    assert!(
        !agents.contains("category=\"comments\""),
        "AGENTS.md advertises comments"
    );
    assert!(
        !serde_json::to_string(search)
            .unwrap()
            .contains(".comments[]"),
        "search_code manual advertises .comments[]"
    );
}
