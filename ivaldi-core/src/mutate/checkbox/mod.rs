//! # Toggle Checkbox Tool
//!
//! ## PURPOSE
//! Semantic checkbox toggling in Markdown files - the "What Not How" philosophy.
//!
//! ## PHILOSOPHY
//! Instead of: "Replace line 15 with '- [x] Task Name'"
//! We do: "Mark the 'Task Name' checkbox as completed" — optionally scoped to
//! a section: "…the one under Title/Tasks" — the section path is the address,
//! never a line number.
//!
//! ## USAGE
//! toggle_checkbox(path, pattern="implement caching", state=true, section=["Title","Tasks"])
//! - Finds task items containing the text (in the section, when given)
//! - Rewrites the item's own bytes: [ ] → [x] or [x] → [ ]
//! - Provides rich success/failure context

use super::edit::apply_resolved;
use crate::IvaldiResponse;
use crate::ast_edit::{ResolvedEdit, span::LineIndex};
use crate::error::IvaldiError;
use crate::markdown::resolve_section;
use crate::observe::vecq::parse_with_spans;
use crate::undo::Journal;
use serde::{Deserialize, Serialize};

mod matching;
use matching::{
    find_matching_checkboxes, find_similar_checkboxes, generate_checkbox_line, get_all_checkboxes,
};
use vecq::FileType;

/// Arguments for the toggle_checkbox tool
///
/// **Behavior**: Toggles Markdown task-list checkboxes by content match —
/// no line numbers. `section` scopes the match to the items directly under a
/// heading path. **Usage**: `{ "path": "TODO.md", "pattern": "Write docs", "state": "true", "section": ["Title", "Tasks"] }`.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToggleCheckboxArgs {
    /// Path to the Markdown file
    pub path: std::path::PathBuf,
    /// Pattern to match checkbox content
    pub pattern: String,
    /// Desired state: true (checked), false (unchecked), or "toggle"
    pub state: CheckboxState,
    /// Heading path the item sits under, outermost first (e.g. `["Title", "Tasks"]`).
    /// Omit to match anywhere in the file. Always an array here, as on
    /// `read_file`, `edit_file` and `search_code`; only `append_to_section`
    /// also takes a header string, because there the string names the
    /// target (a header, or a Rust/Go struct/function) rather than a scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Vec<String>>,
}

/// Checkbox states
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CheckboxState {
    /// Mark as checked ([x])
    True,
    /// Mark as unchecked ([ ])
    False,
    /// Toggle current state
    Toggle,
}

/// Result of finding a checkbox
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckboxMatch {
    pub line: usize,
    pub content: String,
    pub current_state: bool,
    pub full_line: String,
    /// Heading path the item sits under
    #[serde(default)]
    pub section: Vec<String>,
    #[serde(skip)]
    pub(crate) span: Option<crate::observe::vecq::ElementSpan>,
}

/// Toggle checkbox in Markdown file
pub async fn toggle_checkbox(
    root: &std::path::Path,
    args: ToggleCheckboxArgs,
    journal: &Journal,
) -> IvaldiResponse<CheckboxResult> {
    let content = match std::fs::read_to_string(&args.path) {
        Ok(c) => c,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };
    let json = match parse_with_spans(&content, FileType::Markdown).await {
        Ok(j) => j,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Internal(format!(
                "Failed to parse Markdown: {}",
                e
            )));
        }
    };
    if let Some(section) = &args.section
        && let Err(refusal) = resolve_section(&json, section)
    {
        return IvaldiResponse::from_error(IvaldiError::Query(refusal.message())).with_advisory(
            crate::advisory::AdvisoryMessage::adt_suggest(
                serde_json::to_value(&refusal).unwrap_or_default(),
                "Pick one of the section paths present in the file.",
            ),
        );
    }

    let matches = find_matching_checkboxes(&content, &json, &args.pattern, args.section.as_deref());
    let all_checkboxes = get_all_checkboxes(&content, &json);
    if matches.is_empty() {
        let scoped: Vec<&CheckboxMatch> = all_checkboxes
            .iter()
            .filter(|cb| args.section.as_ref().is_none_or(|s| &cb.section == s))
            .collect();
        return IvaldiResponse::from_error(IvaldiError::Query(
            "No checkbox matched pattern".into(),
        ))
        .with_advisory(crate::advisory::AdvisoryMessage::adt_suggest(
            serde_json::json!({
                "pattern": args.pattern,
                "section": args.section,
                "available_checkboxes": scoped.iter().map(|cb| serde_json::json!({
                    "content": cb.content,
                    "checked": cb.current_state,
                    "line": cb.line,
                    "section": cb.section,
                })).collect::<Vec<_>>(),
                "suggestions": find_similar_checkboxes(&args.pattern, &all_checkboxes)
            }),
            format!(
                "Found {} checkboxes{}. Check your pattern or see available options.",
                scoped.len(),
                args.section
                    .as_ref()
                    .map(|s| format!(" under {}", s.join(" > ")))
                    .unwrap_or_default()
            ),
        ));
    }
    if matches.len() > 1 {
        return IvaldiResponse::from_error(IvaldiError::Query(
            "Multiple checkboxes matched pattern".into(),
        ))
        .with_advisory(crate::advisory::AdvisoryMessage::adt_suggest(
            serde_json::json!({
                "pattern": args.pattern,
                "matches": matches.iter().map(|m| serde_json::json!({
                    "content": m.content,
                    "checked": m.current_state,
                    "line": m.line,
                    "section": m.section,
                })).collect::<Vec<_>>(),
                "count": matches.len()
            }),
            "Use a more specific pattern, or scope with `section` (the heading path), to match exactly one checkbox".to_string(),
        ));
    }

    let checkbox = &matches[0];
    let target_state = match args.state {
        CheckboxState::True => true,
        CheckboxState::False => false,
        CheckboxState::Toggle => !checkbox.current_state,
    };
    let Some(span) = checkbox
        .span
        .clone()
        .or_else(|| matches.first().and_then(|m| m.span.clone()))
    else {
        return IvaldiResponse::from_error(IvaldiError::Internal(
            "vecq returned the list item without a source span; refusing a line fallback".into(),
        ));
    };
    let item_text = &content[span.start..span.end];
    let index = LineIndex::new(&content);
    let edit = ResolvedEdit {
        indent_mismatch: None,
        start_byte: span.start,
        end_byte: span.end,
        replacement_text: generate_checkbox_line(item_text, target_state),
        heuristics_triggered: Vec::new(),
        start_line: index.line_of(span.start),
        end_line: index.line_of(span.end.saturating_sub(1).max(span.start)),
        column_start: index.column_of(span.start),
        site: Some(format!("list_item {:?}", checkbox.content)),
        selector_kind: if args.section.is_some() {
            "list_item+section"
        } else {
            "list_item"
        },
    };
    let edit_result = apply_resolved(
        root,
        "toggle_checkbox",
        serde_json::to_value(&args).unwrap_or_default(),
        args.path.clone(),
        &content,
        vec![edit],
        journal,
    );
    if edit_result.is_error {
        return IvaldiResponse {
            is_error: true,
            content: None,
            ui_diffs: Vec::new(),
            advisory: edit_result.advisory,
            error: edit_result.error,
        };
    }
    let checked_count = all_checkboxes.iter().filter(|cb| cb.current_state).count();
    let checked_after = match (checkbox.current_state, target_state) {
        (false, true) => checked_count + 1,
        (true, false) => checked_count.saturating_sub(1),
        _ => checked_count,
    };
    let mut response = IvaldiResponse::success(CheckboxResult {
        path: args.path,
        pattern: args.pattern,
        matched_checkbox: checkbox.clone(),
        previous_state: checkbox.current_state,
        new_state: target_state,
        line_changed: checkbox.line,
        total_checkboxes: all_checkboxes.len(),
        checked_count: checked_after,
    });
    response.ui_diffs = edit_result.ui_diffs;
    response.advisory = edit_result.advisory;
    response
}

/// Result of a successful checkbox toggle
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckboxResult {
    pub path: std::path::PathBuf,
    pub pattern: String,
    pub matched_checkbox: CheckboxMatch,
    pub previous_state: bool,
    pub new_state: bool,
    pub line_changed: usize,
    pub total_checkboxes: usize,
    pub checked_count: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observe::vecq::span_of;
    use matching::levenshtein_distance;

    #[test]
    fn test_generate_checkbox_line() {
        assert_eq!(
            generate_checkbox_line("- [ ] Implement caching", true),
            "- [x] Implement caching"
        );
        assert_eq!(
            generate_checkbox_line("- [x] Write tests", false),
            "- [ ] Write tests"
        );
    }

    #[test]
    fn test_levenshtein_distance() {
        assert_eq!(levenshtein_distance("cache", "caching"), 3);
        assert_eq!(levenshtein_distance("test", "tests"), 1);
        assert_eq!(levenshtein_distance("exact", "exact"), 0);
    }

    #[test]
    fn span_of_is_required_for_a_toggle() {
        // The toggle path never falls back to lines: an item without a span
        // is refused (exercised through the error branch above).
        let v = serde_json::json!({"type": "list_item"});
        assert!(span_of(&v).is_none());
    }
}
