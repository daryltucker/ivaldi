//! IVALDI_MAX_CONTENT, limit/offset and the two query modes.

use super::super::*;
use std::env;

#[tokio::test]
async fn test_search_code_no_max_content() {
    // Test: Without IVALDI_MAX_CONTENT set, all results returned
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }

    let temp_dir = tempfile::tempdir().unwrap();
    // Create a single Rust file with functions
    let rust_code = r#"
fn function_0() { let x = 1; }
fn function_1() { let x = 2; }
fn function_2() { let x = 3; }
fn function_3() { let x = 4; }
fn function_4() { let x = 5; }
"#;
    let file_path = temp_dir.path().join("test.rs");
    std::fs::write(&file_path, rust_code).unwrap();

    let args = SearchCodeArgs {
        path: file_path.clone(), // Use single file for simplicity
        query: Some(".functions[]".to_string()),
        category: None,
        name_pattern: None,
        section: None,
        language: Some("rust".to_string()),
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    };

    let response = search_code(args).await;
    assert!(!response.is_error, "Should not error: {:?}", response.error);
    if let Some(content) = response.content {
        let arr = content.as_array().unwrap();
        assert_eq!(
            arr.len(),
            5,
            "Should return all 5 functions, got: {}",
            arr.len()
        );
    } else {
        panic!("No content in response");
    }
}

#[tokio::test]
async fn test_search_code_with_limit() {
    // Test: limit parameter works
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }

    let temp_dir = tempfile::tempdir().unwrap();
    let rust_code = r#"
fn function_0() { let x = 1; }
fn function_1() { let x = 2; }
fn function_2() { let x = 3; }
fn function_3() { let x = 4; }
fn function_4() { let x = 5; }
fn function_5() { let x = 6; }
fn function_6() { let x = 7; }
fn function_7() { let x = 8; }
fn function_8() { let x = 9; }
fn function_9() { let x = 10; }
"#;
    let file_path = temp_dir.path().join("test.rs");
    std::fs::write(&file_path, rust_code).unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: Some(".functions[]".to_string()),
        category: None,
        name_pattern: None,
        section: None,
        language: Some("rust".to_string()),
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 3,
        offset: 0,
    };

    let response = search_code(args).await;
    assert!(!response.is_error, "Should not error: {:?}", response.error);
    if let Some(content) = response.content {
        let arr = content.as_array().unwrap();
        assert_eq!(
            arr.len(),
            3,
            "Should return only 3 results due to limit, got: {}",
            arr.len()
        );
    } else {
        panic!("No content in response");
    }
}

#[tokio::test]
async fn test_search_code_with_offset() {
    // Test: offset parameter works for pagination
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }

    let temp_dir = tempfile::tempdir().unwrap();
    let rust_code = r#"
fn function_0() { let x = 1; }
fn function_1() { let x = 2; }
fn function_2() { let x = 3; }
fn function_3() { let x = 4; }
fn function_4() { let x = 5; }
"#;
    let file_path = temp_dir.path().join("test.rs");
    std::fs::write(&file_path, rust_code).unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: Some(".functions[]".to_string()),
        category: None,
        name_pattern: None,
        section: None,
        language: Some("rust".to_string()),
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 2,
        offset: 2,
    };

    let response = search_code(args).await;
    assert!(!response.is_error, "Should not error: {:?}", response.error);
    if let Some(content) = response.content {
        let arr = content.as_array().unwrap();
        assert_eq!(
            arr.len(),
            2,
            "Should return 2 results starting from offset 2, got: {}",
            arr.len()
        );
    } else {
        panic!("No content in response");
    }
}

#[tokio::test]
async fn test_search_friendly_mode_functions_with_pattern() {
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }
    let temp_dir = tempfile::tempdir().unwrap();
    let file_path = temp_dir.path().join("lib.rs");
    std::fs::write(
        &file_path,
        "fn test_alpha() {}\nfn test_beta() {}\nfn other() {}\n",
    )
    .unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: None,
        category: Some("functions".to_string()),
        name_pattern: Some("test_.*".to_string()),
        section: None,
        language: Some("rust".to_string()),
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    };
    let response = search_code(args).await;
    assert!(!response.is_error, "{:?}", response.error);
    let arr = response.content.unwrap();
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 2, "only the test_ functions: {arr:?}");
}

#[tokio::test]
async fn test_search_friendly_mode_markdown_headers() {
    unsafe {
        env::remove_var("IVALDI_MAX_CONTENT");
    }
    let temp_dir = tempfile::tempdir().unwrap();
    let file_path = temp_dir.path().join("doc.md");
    std::fs::write(&file_path, "# Alpha\n\n## Beta Setup\n\n## Gamma\n").unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: None,
        category: Some("headers".to_string()),
        name_pattern: Some("Setup".to_string()),
        section: None,
        language: None,
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    };
    let response = search_code(args).await;
    assert!(!response.is_error, "{:?}", response.error);
    let arr = response.content.unwrap();
    let arr = arr.as_array().unwrap();
    assert_eq!(arr.len(), 1, "content-filtered header: {arr:?}");
}

#[tokio::test]
async fn test_search_unknown_category_refused() {
    let temp_dir = tempfile::tempdir().unwrap();
    let file_path = temp_dir.path().join("lib.rs");
    std::fs::write(&file_path, "fn a() {}\n").unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: None,
        category: Some("nonsense".to_string()),
        name_pattern: None,
        section: None,
        language: None,
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    };
    let response = search_code(args).await;
    assert!(response.is_error, "unknown category must refuse");
    assert!(format!("{:?}", response.error).contains("nonsense"));
}

#[tokio::test]
async fn test_search_neither_query_nor_category_refused() {
    let temp_dir = tempfile::tempdir().unwrap();
    let file_path = temp_dir.path().join("lib.rs");
    std::fs::write(&file_path, "fn a() {}\n").unwrap();

    let args = SearchCodeArgs {
        path: file_path,
        query: None,
        category: None,
        name_pattern: None,
        section: None,
        language: None,
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    };
    let response = search_code(args).await;
    assert!(response.is_error);
}
