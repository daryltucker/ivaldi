//! Markdown branch: sections addressed by heading path: `section: ["Title", "Tasks"]`
//!
//! The section end is the byte after the last element whose heading path has
//! the section as a prefix (plus its trailing trivia) — subsections included,
//! because "the section" includes them. An empty section ends after its
//! heading. The old "next header's line_start" arithmetic is gone.

use super::{AppendResult, AppendToSectionArgs, InsertPosition, SectionBounds, SectionType};
use crate::IvaldiResponse;
use crate::ast_edit::ResolvedEdit;
use crate::ast_edit::span::{LineIndex, newline_style};
use crate::error::IvaldiError;
use crate::markdown::sections::{path_of_header_text, resolve_section};
use crate::mutate::edit::apply_resolved;
use crate::observe::vecq::parse_with_spans;
use crate::undo::Journal;
use vecq::FileType;

/// Append to a Markdown section.
pub(super) async fn append(
    content: &str,
    root: &std::path::Path,
    args: AppendToSectionArgs,
    journal: &Journal,
) -> IvaldiResponse<AppendResult> {
    let json = match parse_with_spans(content, FileType::Markdown).await {
        Ok(j) => j,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Internal(format!(
                "Failed to parse Markdown: {}",
                e
            )));
        }
    };
    let path = match args.section.as_markdown_path(&json) {
        Some(p) => p,
        None => {
            return IvaldiResponse::from_error(IvaldiError::Query(format!(
                "Header '{}' not found",
                args.section.display()
            )))
            .with_advisory(crate::AdvisoryMessage::adt_suggest(
                serde_json::json!({ "sections": crate::markdown::section_paths(&json) }),
                "Use one of the heading paths present in the file.",
            ));
        }
    };
    let section = match resolve_section(&json, &path) {
        Ok(s) => s,
        Err(refusal) => {
            return IvaldiResponse::from_error(IvaldiError::Query(refusal.message()))
                .with_advisory(crate::AdvisoryMessage::adt_suggest(
                    serde_json::to_value(&refusal).unwrap_or_default(),
                    "Pick one of the section paths present in the file.",
                ));
        }
    };
    let at = match args.position {
        InsertPosition::End => section.own_end_byte(),
        InsertPosition::Start | InsertPosition::AfterHeader => section.after_heading_byte(content),
    };
    let Some(at) = at else {
        return IvaldiResponse::from_error(IvaldiError::Internal(
            "vecq returned the section without source spans; refusing a line fallback".into(),
        ));
    };

    let index = LineIndex::new(content);
    let nl = newline_style(content);
    let insert_line = index.line_of(at);
    let section_bounds = SectionBounds {
        start_line: section.start_byte().map(|b| index.line_of(b)).unwrap_or(1),
        end_line: index.line_of(section.end_byte().unwrap_or(at).saturating_sub(1)),
        section_type: SectionType::MarkdownHeader,
    };
    // Insert on its own line(s); if the insertion point is EOF without a
    // final newline, open a new line first.
    let body = args.content.trim_end_matches(['\r', '\n']);
    let mut text = String::new();
    if at > 0 && !content[..at].ends_with('\n') {
        text.push_str(nl);
    }
    text.push_str(&body.replace("\r\n", "\n").replace('\n', nl));
    text.push_str(nl);
    let edit = ResolvedEdit {
        indent_mismatch: None,
        start_byte: at,
        end_byte: at,
        replacement_text: text,
        heuristics_triggered: Vec::new(),
        start_line: insert_line,
        end_line: insert_line,
        column_start: 1,
        site: Some(format!("section {}", path.join(" > "))),
        selector_kind: "section",
    };
    let edit_result = apply_resolved(
        root,
        "append_to_section",
        serde_json::to_value(&args).unwrap_or_default(),
        args.path.clone(),
        content,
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
    let mut response = IvaldiResponse::success(AppendResult {
        path: args.path,
        section: args.section,
        inserted_at_line: insert_line,
        section_bounds,
        content_length: args.content.len(),
    });
    response.ui_diffs = edit_result.ui_diffs;
    response.advisory = edit_result.advisory;
    response
}

impl super::SectionSelector {
    /// The heading path this selector names in `json`: an array as is, a
    /// string by header text (with or without its `#` marks).
    pub(super) fn as_markdown_path(&self, json: &serde_json::Value) -> Option<Vec<String>> {
        match self {
            Self::Path(p) => Some(p.clone()),
            Self::Name(text) => path_of_header_text(json, text),
        }
    }
}
