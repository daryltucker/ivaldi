use crate::ast_edit::*;
use vecq::FileType;

#[tokio::test]
async fn test_edit_lines() {
    let content = "line1\nline2\nline3";
    let selector = EditSelector::Lines(2, 2);
    let replacement = "new_line2";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    assert_eq!(outcome.content, "line1\nnew_line2\nline3");
}

#[tokio::test]
async fn test_edit_grep() {
    let content = "foo = 1\nbar = 2";
    let selector = EditSelector::Grep("bar".to_string());
    let replacement = "bar = 3";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    assert_eq!(outcome.content, "foo = 1\nbar = 3");
}

#[tokio::test]
async fn test_edit_node_rust() {
    let content = "fn main() {\n    println!(\"old\");\n}";
    let selector = EditSelector::Node(".functions[] | select(.name == \"main\")".to_string());
    let replacement = "fn main() {\n    println!(\"new\");\n}";
    let outcome = edit_content(content, FileType::Rust, selector, replacement)
        .await
        .unwrap();
    assert!(outcome.content.contains("new"));
    assert!(!outcome.content.contains("old"));
}

#[tokio::test]
async fn test_edit_error_no_grep_match() {
    let content = "foo";
    let selector = EditSelector::Grep("bar".to_string());
    let result = edit_content(content, FileType::Text, selector, "baz").await;
    assert!(result.is_err());
}

#[tokio::test]
async fn test_anchor_trimming() {
    let content = "line1\nline2\nline3\nline4\nline5";
    let selector = EditSelector::Lines(3, 3);
    // Agent includes line2 and line4 as anchors
    let replacement = "line2\nNEW_LINE3\nline4";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // When using explicit from_line/to_line (EditSelector::Lines),
    // anchor detection should be DISABLED.
    // So "line2" and "line4" should appear TWICE (duplicated)
    assert!(outcome.content.contains("line2\nline2"));
    assert!(outcome.content.contains("line4\nline4"));
    // Should NOT have anchor_trimming heuristics
    assert!(
        !outcome
            .heuristics_triggered
            .contains(&"anchor_trimming_leading".to_string())
    );
    assert!(
        !outcome
            .heuristics_triggered
            .contains(&"anchor_trimming_trailing".to_string())
    );
}

#[tokio::test]
async fn test_indentation_healing() {
    let content = "parent:\n    child: old";
    let selector = EditSelector::Lines(2, 2);
    // Agent provides "naked" replacement
    let replacement = "child: new";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // Indentation (4 spaces) should be inherited
    assert_eq!(outcome.content, "parent:\n    child: new");
    assert!(
        outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}

#[tokio::test]
async fn test_no_healing_for_large_blocks() {
    let content = "parent:\n    child: old";
    let selector = EditSelector::Lines(2, 2);
    // Replacement is many lines - we assume agent knows what they are doing
    // Using > 100 lines to avoid the heuristic
    let mut replacement = String::new();
    for i in 0..110 {
        replacement.push_str(&format!("line{}\n", i));
    }
    let outcome = edit_content(content, FileType::Text, selector, &replacement)
        .await
        .unwrap();
    // Should NOT be indented
    assert!(outcome.content.contains("parent:\nline0"));
    assert!(
        !outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}

#[tokio::test]
async fn test_indentation_healing_tabs() {
    let content = "parent:\n\tchild: old";
    let selector = EditSelector::Lines(2, 2);
    // Agent provides "naked" replacement
    let replacement = "child: new";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // Tab indentation should be inherited
    assert_eq!(outcome.content, "parent:\n\tchild: new");
    assert!(
        outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}

#[tokio::test]
async fn test_indentation_healing_multiline() {
    let content = "def my_func():\n    # original code\n    pass";
    let selector = EditSelector::Lines(2, 3);
    // Agent provides "naked" multi-line replacement
    let replacement = "print('hello')\nreturn True";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // Every line should get the 4-space indentation
    assert_eq!(
        outcome.content,
        "def my_func():\n    print('hello')\n    return True"
    );
    assert!(
        outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}

#[tokio::test]
async fn test_no_double_indentation() {
    let content = "parent:\n    child: old";
    let selector = EditSelector::Lines(2, 2);
    // Agent ALREADY provided indentation
    let replacement = "    child: new";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // Should NOT double up to 8 spaces
    assert_eq!(outcome.content, "parent:\n    child: new");
    assert!(
        !outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}

#[tokio::test]
async fn test_no_healing_for_mixed_indentation_with_proper_first_line() {
    let content = "def test():\n    return (\n        True\n    )";
    let selector = EditSelector::Lines(3, 4);
    // Agent correctly indents the first line (8 spaces), but subsequent lines have col 0 (like a top-level var)
    let replacement = "        False\n    )\n\nTOP_LEVEL = 1";
    let outcome = edit_content(content, FileType::Text, selector, replacement)
        .await
        .unwrap();
    // Since first line of replacement is indented, it shouldn't shift everything by target base (which is 8)
    assert_eq!(
        outcome.content,
        "def test():\n    return (\n        False\n    )\n\nTOP_LEVEL = 1"
    );
    assert!(
        !outcome
            .heuristics_triggered
            .contains(&"indentation_healing".to_string())
    );
}
