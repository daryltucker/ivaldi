//! Support for the edit tools: selector construction (exactly one),
//! RichEditError → response mapping with Crime Scene advisories, and
//! heuristic/diff rendering.

use crate::IvaldiResponse;
use crate::ast_edit::{EditSelector, RichEditError};
use crate::error::IvaldiError;
use crate::mutate::types::EditFileArgs;
use std::path::Path;

/// Determine the selector from args, enforcing exactly one.
pub(super) fn build_selector(args: &EditFileArgs) -> Result<EditSelector, IvaldiError> {
    let mut selectors: Vec<EditSelector> = Vec::new();
    match (&args.query, &args.section) {
        (Some(q), Some(section)) => {
            selectors.push(EditSelector::NodeInSection(q.clone(), section.clone()))
        }
        (Some(q), None) => selectors.push(EditSelector::Node(q.clone())),
        (None, Some(_)) => {
            return Err(IvaldiError::InvalidArgument(
                "`section` scopes a `query`; give the query (e.g. `.list_items[1]`), or use append_to_section / toggle_checkbox for whole-section operations".into(),
            ));
        }
        (None, None) => {}
    }
    if let Some(a) = &args.anchor {
        selectors.push(EditSelector::Anchor(a.clone()));
    }
    if let Some(g) = &args.grep {
        selectors.push(EditSelector::Grep(g.clone()));
    }
    if let (Some(f), Some(t)) = (args.from_line, args.to_line) {
        selectors.push(EditSelector::Lines(f, t));
    }
    match selectors.len() {
        0 => Err(IvaldiError::InvalidArgument(
            "Edit requires exactly one selector: query, anchor, grep, or from_line/to_line".into(),
        )),
        1 => Ok(selectors.pop().expect("len checked to be 1")),
        n => Err(IvaldiError::InvalidArgument(format!(
            "Edit requires exactly ONE selector, got {} (query/anchor/grep/from_line+to_line are mutually exclusive)",
            n
        ))),
    }
}

/// Map a RichEditError into (IvaldiError, Crime Scene advisories) with the
/// real file path stamped into the context.
fn map_rich_error(
    path: &Path,
    rich_error: RichEditError,
) -> (IvaldiError, Vec<crate::AdvisoryMessage>) {
    let path_str = path.to_string_lossy().to_string();
    match rich_error {
        RichEditError::NoMatch(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("No nodes matched query".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::Ambiguous(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("Ambiguous edit: multiple nodes matched".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::InvalidLineRange(msg) => (IvaldiError::InvalidArgument(msg), vec![]),
        RichEditError::GrepNoMatch(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("No line matched grep pattern".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::GrepAmbiguous(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("Ambiguous edit: multiple lines matched grep pattern".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::AnchorNoMatch(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("Anchor text not found in file".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::AnchorAmbiguous(mut context) => {
            context.file_info.path = path_str;
            (
                IvaldiError::Query("Ambiguous edit: anchor matched multiple times".into()),
                vec![context.to_advisory()],
            )
        }
        RichEditError::OverlappingEdits(msg) => (
            IvaldiError::InvalidArgument(format!(
                "Overlapping edits are contradictory instructions: {}",
                msg
            )),
            vec![],
        ),
        RichEditError::MissingSpan {
            query,
            element,
            context_window,
        } => (
            IvaldiError::Internal(format!(
                "vecq returned {} (query {}) without a source span; refusing to splice by line",
                element, query
            )),
            vec![crate::AdvisoryMessage::tool_warn(serde_json::json!({
                "issue": "missing_span",
                "element": element,
                "query": query,
                "context_window": context_window,
                "note": "This is a violation of the vecq source-span contract, not an addressing error. Use `anchor` for this edit and report the file type.",
            }))],
        ),
        RichEditError::IndentationMismatch(repl, target) => (
            IvaldiError::InvalidArgument(format!(
                "Indentation mismatch: replacement has {} spaces, target has {} spaces. Write at indent 0 (tool shifts) or at exact target indent ({} spaces).",
                repl, target, target
            )),
            vec![],
        ),
        RichEditError::Vecq(e) => (IvaldiError::Query(format!("Vecq error: {}", e)), vec![]),
        RichEditError::Anyhow(e) => (
            IvaldiError::Internal(format!("Internal error: {}", e)),
            vec![],
        ),
    }
}

pub(super) fn rich_error_response<T>(path: &Path, rich_error: RichEditError) -> IvaldiResponse<T> {
    let (error, advisories) = map_rich_error(path, rich_error);
    let mut response = IvaldiResponse::from_error(error);
    response.advisory.extend(advisories);
    response
}

pub(super) fn heuristic_advisories(heuristics_triggered: &[String]) -> Vec<crate::AdvisoryMessage> {
    heuristics_triggered
        .iter()
        .map(|h| {
            let msg: String = match h.as_str() {
                "indentation_healing" => "Surgical content was indented to match the target site's structural depth.".into(),
                "anchor_trimming_leading" => "Leading anchor line detected and removed from replacement string.".into(),
                "anchor_trimming_trailing" => "Trailing anchor line detected and removed from replacement string.".into(),
                "separator_trimming" => "The replacement ended with the separator (`,`/`;`) that follows the element in the file; the duplicate was dropped. Write the element exactly as read_file --query returns it, without the separator.".into(),
                "grep_multi_line_replacement" => "NOTE: Grep matched 1 line but replacement has multiple lines. Only the matched line was replaced. Use 'from_line'/'to_line' or an AST query to replace multi-line blocks.".into(),
                _ => "Surgery heuristic applied during edit.".into(),
            };
            crate::AdvisoryMessage::tool_info(msg)
        })
        .collect()
}

/// One info advisory per element edited by `query`: the element and where it
/// sat (lines + column) — for the human reading along; never an address the
/// agent has to supply.
pub(super) fn site_advisories(sites: &[crate::ast_edit::EditSite]) -> Vec<crate::AdvisoryMessage> {
    let mut out = Vec::new();
    for s in sites.iter().filter(|s| s.element.is_some()) {
        out.push(crate::AdvisoryMessage::tool_info(serde_json::json!({
            "edited": s.element,
            "line_start": s.line_start,
            "line_end": s.line_end,
            "column_start": s.column_start,
        })));
        // Insight, not adjustment — the edit was written as sent.
        if let Some(m) = s.indent_mismatch {
            out.push(crate::AdvisoryMessage::tool_warn(serde_json::json!({
                "indent_mismatch": s.element,
                "expected_min_indent": m.expected,
                "found_min_indent": m.found,
                "note": "The replacement's continuation lines are indented less than the element they replaced. It was written as sent. read_file --query returns the first line without its indent and the rest as in the file."
            })));
        }
    }
    out
}

pub(super) fn unified_diff(original: &str, modified: &str, path_display: &str) -> String {
    similar::TextDiff::from_lines(original, modified)
        .unified_diff()
        .context_radius(3)
        .header(path_display, path_display)
        .to_string()
}

/// Marker stored in `AdvisoryMessage.reference` for agent-addressed diff
/// advisories — lets the server layer apply the session `diffs` mode
/// (always/heuristic/never) without string-matching content.
pub const DIFF_ADVISORY_REF: &str = "ui_diff";

/// Max lines of diff shown to the agent before truncation.
const DIFF_ADVISORY_MAX_LINES: usize = 80;

/// Cap a diff for agent consumption: line-capped with an explicit truncation
/// marker, and byte-capped by IVALDI_MAX_CONTENT.
pub(crate) fn cap_diff(diff: &str) -> String {
    let byte_cap = std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(usize::MAX);

    let mut out = String::new();
    let mut truncated = false;
    for (i, line) in diff.lines().enumerate() {
        if i >= DIFF_ADVISORY_MAX_LINES || out.len() + line.len() + 1 > byte_cap {
            truncated = true;
            break;
        }
        out.push_str(line);
        out.push('\n');
    }
    if truncated {
        out.push_str("... [diff truncated]\n");
    }
    out
}

/// Build the agent-addressed diff advisory: attached by default only when
/// heuristics changed something the agent didn't author.
/// default only when heuristics changed something the agent didn't author;
/// the server layer may add/remove it per the session `diffs` mode.
pub(crate) fn diff_advisory(
    heuristics_triggered: &[String],
    diffs: &[String],
) -> crate::AdvisoryMessage {
    let capped: Vec<String> = diffs.iter().map(|d| cap_diff(d)).collect();
    let note = if heuristics_triggered.is_empty() {
        "Diff of the applied edit."
    } else {
        "The applied content differs from the replacement you supplied (heuristics listed). This diff is what actually landed."
    };
    let mut advisory = crate::AdvisoryMessage::tool_warn(serde_json::json!({
        "note": note,
        "heuristics": heuristics_triggered,
        "diff": capped.join("\n"),
    }));
    advisory.reference = Some(DIFF_ADVISORY_REF.to_string());
    advisory
}

/// Public entry for the server layer: build an agent-addressed diff advisory
/// from a response's `ui_diffs` (used when the session diff mode is `always`).
pub fn agent_diff_advisory(diffs: &[String]) -> crate::AdvisoryMessage {
    diff_advisory(&[], diffs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cap_diff_line_cap() {
        // A 400-line edit must not return 400 lines to the agent.
        let big: String = (0..400).map(|i| format!("+line{}\n", i)).collect();
        let capped = cap_diff(&big);
        assert!(capped.lines().count() <= 81, "{}", capped.lines().count());
        assert!(capped.ends_with("... [diff truncated]\n"));
    }

    #[test]
    fn test_cap_diff_small_untouched() {
        let small = "+a\n-b\n";
        assert_eq!(cap_diff(small), small);
    }

    #[test]
    fn test_diff_advisory_is_marked() {
        let adv = diff_advisory(&["indentation_healing".into()], &["+x\n".into()]);
        assert_eq!(adv.reference.as_deref(), Some(DIFF_ADVISORY_REF));
        let content = adv.content.to_string();
        assert!(content.contains("indentation_healing"));
        assert!(content.contains("+x"));
    }
}
