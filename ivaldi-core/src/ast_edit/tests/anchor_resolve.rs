use crate::ast_edit::*;
use vecq::FileType;

// ============================================================================
// Anchor selector — exact text match, uniqueness enforced
// ============================================================================

#[tokio::test]
async fn test_anchor_unique_multiline_replace() {
    let content = "fn a() {\n    old_body();\n    more();\n}\n\nfn b() {}\n";
    let anchor = "    old_body();\n    more();";
    let replacement = "    new_body();";
    let outcome = edit_content(
        content,
        FileType::Text,
        EditSelector::Anchor(anchor.to_string()),
        replacement,
    )
    .await
    .unwrap();
    assert_eq!(
        outcome.content,
        "fn a() {\n    new_body();\n}\n\nfn b() {}\n"
    );
    // Anchor edits are literal: no Smart Surgery heuristics fire.
    assert!(outcome.heuristics_triggered.is_empty());
}

#[tokio::test]
async fn test_anchor_zero_match_gives_context() {
    let content = "line one\n    let value = compute(42);\nline three\n";
    // Close but wrong: agent mis-remembered the argument
    let anchor = "let value = compute(43);";
    let result = edit_content(
        content,
        FileType::Text,
        EditSelector::Anchor(anchor.to_string()),
        "x",
    )
    .await;
    match result {
        Err(RichEditError::AnchorNoMatch(ctx)) => {
            assert_eq!(ctx.closest_line, Some(2));
            assert!(
                ctx.context_window
                    .iter()
                    .any(|l| l.contains("let value = compute(42);")),
                "window shows the real text: {:?}",
                ctx.context_window
            );
        }
        other => panic!("expected AnchorNoMatch, got {:?}", other.map(|o| o.content)),
    }
}

#[tokio::test]
async fn test_anchor_ambiguous_lists_line_numbers() {
    let content = "call();\nmiddle\ncall();\n";
    let result = edit_content(
        content,
        FileType::Text,
        EditSelector::Anchor("call();".to_string()),
        "x",
    )
    .await;
    match result {
        Err(RichEditError::AnchorAmbiguous(ctx)) => {
            assert_eq!(ctx.match_lines, vec![1, 3]);
            assert_eq!(ctx.matches.len(), 2);
            assert!(!ctx.matches[0].context.is_empty());
        }
        other => panic!(
            "expected AnchorAmbiguous, got {:?}",
            other.map(|o| o.content)
        ),
    }
}

#[tokio::test]
async fn test_anchor_mid_line_splice() {
    let content = "let x = compute(1) + compute_other(2);\n";
    let outcome = edit_content(
        content,
        FileType::Text,
        EditSelector::Anchor("compute(1)".to_string()),
        "compute(9)",
    )
    .await
    .unwrap();
    assert_eq!(outcome.content, "let x = compute(9) + compute_other(2);\n");
}

#[tokio::test]
async fn test_anchor_empty_is_refused() {
    let result = edit_content(
        "abc",
        FileType::Text,
        EditSelector::Anchor(String::new()),
        "x",
    )
    .await;
    assert!(result.is_err());
}

// ============================================================================
// Resolve-then-apply — selectors resolved against original buffer, applied in one pass
// ============================================================================

#[tokio::test]
async fn test_apply_edits_descending_line_addressed() {
    // Two line-addressed edits: the earlier edit grows the file; the later
    // edit must still land where the ORIGINAL buffer said.
    let content = "l1\nl2\nl3\nl4\nl5\n";
    let e1 = resolve_edit(
        content,
        FileType::Text,
        EditSelector::Lines(2, 2),
        "l2a\nl2b\nl2c",
    )
    .await
    .unwrap();
    let e2 = resolve_edit(content, FileType::Text, EditSelector::Lines(4, 4), "L4")
        .await
        .unwrap();
    let (result, _) = apply_edits(content, vec![e1, e2]).unwrap();
    assert_eq!(result, "l1\nl2a\nl2b\nl2c\nl3\nL4\nl5\n");
}

#[tokio::test]
async fn test_apply_edits_overlap_is_hard_error() {
    let content = "l1\nl2\nl3\nl4\n";
    let e1 = resolve_edit(content, FileType::Text, EditSelector::Lines(1, 3), "x")
        .await
        .unwrap();
    let e2 = resolve_edit(content, FileType::Text, EditSelector::Lines(3, 4), "y")
        .await
        .unwrap();
    match apply_edits(content, vec![e1, e2]) {
        Err(RichEditError::OverlappingEdits(msg)) => {
            assert!(msg.contains("1-3"), "{msg}");
            assert!(msg.contains("3-4"), "{msg}");
        }
        other => panic!("expected OverlappingEdits, got {:?}", other.map(|_| ())),
    }
}

#[tokio::test]
async fn test_apply_edits_mixed_anchor_and_lines() {
    let content = "alpha\nbeta gamma\ndelta\n";
    let e1 = resolve_edit(
        content,
        FileType::Text,
        EditSelector::Anchor("gamma".to_string()),
        "GAMMA",
    )
    .await
    .unwrap();
    let e2 = resolve_edit(content, FileType::Text, EditSelector::Lines(3, 3), "DELTA")
        .await
        .unwrap();
    let (result, _) = apply_edits(content, vec![e2, e1]).unwrap();
    assert_eq!(result, "alpha\nbeta GAMMA\nDELTA\n");
}

// ============================================================================
// Failure context windows — ±N lines numbered so the agent's next edit lands without re-reading
// ============================================================================

#[tokio::test]
async fn test_node_no_match_has_context_window() {
    let content = "fn alpha() {}\n\nfn beta() {}\n";
    let result = edit_content(
        content,
        FileType::Rust,
        EditSelector::Node(".functions[] | select(.name == \"alpah\")".to_string()),
        "x",
    )
    .await;
    match result {
        Err(RichEditError::NoMatch(ctx)) => {
            assert!(
                !ctx.similar_names.is_empty(),
                "alpah should suggest alpha: {:?}",
                ctx.similar_names
            );
            assert!(
                ctx.context_window.iter().any(|l| l.contains("fn alpha")),
                "window centered on the suggestion: {:?}",
                ctx.context_window
            );
        }
        other => panic!("expected NoMatch, got {:?}", other.map(|o| o.content)),
    }
}

#[tokio::test]
async fn test_grep_no_match_has_context_window() {
    let content = "one\ntwo\nTHREE-ish\nfour\n";
    let result = edit_content(
        content,
        FileType::Text,
        EditSelector::Grep("three".to_string()),
        "x",
    )
    .await;
    match result {
        Err(RichEditError::GrepNoMatch(ctx)) => {
            assert!(
                !ctx.context_window.is_empty(),
                "case-insensitive candidate found: {:?}",
                ctx
            );
            assert!(ctx.context_window.iter().any(|l| l.contains("THREE-ish")));
        }
        other => panic!("expected GrepNoMatch, got {:?}", other.map(|o| o.content)),
    }
}

#[tokio::test]
async fn test_grep_ambiguous_matches_have_context() {
    let content = "x = 1\ny\nx = 2\n";
    let result = edit_content(
        content,
        FileType::Text,
        EditSelector::Grep("^x = ".to_string()),
        "z",
    )
    .await;
    match result {
        Err(RichEditError::GrepAmbiguous(ctx)) => {
            assert_eq!(ctx.matches.len(), 2);
            assert!(!ctx.matches[0].context.is_empty());
        }
        other => panic!("expected GrepAmbiguous, got {:?}", other.map(|o| o.content)),
    }
}

// ============================================================================
// CRLF preservation
// ============================================================================

#[tokio::test]
async fn test_crlf_file_stays_crlf_after_line_edit() {
    let content = "one\r\ntwo\r\nthree\r\n";
    let outcome = edit_content(
        content,
        FileType::Text,
        EditSelector::Lines(2, 2),
        "TWO-A\nTWO-B",
    )
    .await
    .unwrap();
    assert_eq!(outcome.content, "one\r\nTWO-A\r\nTWO-B\r\nthree\r\n");
    assert!(
        !outcome.content.contains("\n\n") && !outcome.content.replace("\r\n", "").contains('\r'),
        "uniform CRLF: {:?}",
        outcome.content
    );
}

#[tokio::test]
async fn test_crlf_file_line_deletion_consumes_full_ending() {
    let content = "one\r\ntwo\r\nthree\r\n";
    let outcome = edit_content(content, FileType::Text, EditSelector::Lines(2, 2), "")
        .await
        .unwrap();
    assert_eq!(outcome.content, "one\r\nthree\r\n");
}

#[tokio::test]
async fn test_crlf_insertion_uses_crlf() {
    let content = "one\r\nthree\r\n";
    let outcome = edit_content(content, FileType::Text, EditSelector::Lines(2, 1), "two")
        .await
        .unwrap();
    assert_eq!(outcome.content, "one\r\ntwo\r\nthree\r\n");
}

// ============================================================================
// Markdown failure context (targets.rs markdown branch)
// ============================================================================

#[tokio::test]
async fn test_markdown_no_match_lists_headers_and_items() {
    let content = "# Alpha\n\n- [ ] task one\n\n## Beta\n\ntext\n";
    let result = edit_content(
        content,
        FileType::Markdown,
        EditSelector::Node(".headers[] | select(.content == \"Gamma\")".to_string()),
        "x",
    )
    .await;
    match result {
        Err(RichEditError::NoMatch(ctx)) => {
            let targets = ctx.available_targets.expect("targets");
            assert!(
                targets.headers.iter().any(|h| h.name.contains("Alpha")),
                "headers listed: {:?}",
                targets.headers
            );
            assert!(
                targets
                    .list_items
                    .iter()
                    .any(|i| i.content.contains("task one")),
                "list items listed: {:?}",
                targets.list_items
            );
        }
        other => panic!("expected NoMatch, got {:?}", other.map(|o| o.content)),
    }
}

#[tokio::test]
async fn test_generic_filetype_no_match_uses_elements() {
    // File types outside the code/markdown sets take the generic branch of
    // the available-targets builder ("elements").
    let content = "key: value\nother: thing\n";
    let result = edit_content(
        content,
        FileType::Yaml,
        EditSelector::Node(".missing[] | select(.name == \"nope\")".to_string()),
        "x",
    )
    .await;
    assert!(result.is_err(), "no match must refuse");
}
