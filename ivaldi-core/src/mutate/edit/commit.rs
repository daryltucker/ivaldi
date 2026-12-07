//! Preview or write a resolved edit outcome (shared by edit_file and edit_files).

use super::super::types::{EditPreview, WriteFileArgs};
use super::super::write::write_file_as;
use super::support::{diff_advisory, heuristic_advisories, site_advisories, unified_diff};
use crate::IvaldiResponse;
use crate::undo::{Journal, types::Provenance};
use std::path::{Path, PathBuf};

/// Preview or write an edit outcome, with heuristics, site and diff advisories.
pub(super) fn commit_outcome(
    root: &Path,
    path: PathBuf,
    content: &str,
    outcome: crate::ast_edit::EditOutcome,
    preview: bool,
    journal: &Journal,
    provenance: Provenance,
) -> IvaldiResponse<serde_json::Value> {
    let mut advisories = heuristic_advisories(&outcome.heuristics_triggered);
    advisories.extend(site_advisories(&outcome.sites));
    let path_display = path.display().to_string();
    let final_content = outcome.content.clone();

    // === PREVIEW MODE ===
    if preview {
        let diff = unified_diff(content, &final_content, &path_display);

        // Count the changed lines from the hunks, not the `---`/`+++`
        // header: a one-line swap used to report `lines_changed: 4`
        // (two header lines plus the pair). `lines_changed` is the larger
        // of added/removed — what a reader calls "N lines changed".
        let lines_added = diff
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .count();
        let lines_removed = diff
            .lines()
            .filter(|l| l.starts_with('-') && !l.starts_with("---"))
            .count();

        let preview = EditPreview {
            path: path.clone(),
            diff: diff.clone(),
            lines_added,
            lines_removed,
            lines_changed: lines_added.max(lines_removed),
            heuristics_triggered: outcome.heuristics_triggered.clone(),
        };

        let mut response: IvaldiResponse<EditPreview> = IvaldiResponse::success(preview);
        response.advisory.push(crate::AdvisoryMessage::tool_info(
            "PREVIEW MODE: No changes written. Set preview:false to apply.",
        ));
        response.advisory.extend(advisories);

        if !diff.is_empty() {
            response.ui_diffs.push(format!("```diff\n{}\n```", diff));
        }

        // Convert to generic Response for return
        return IvaldiResponse {
            is_error: response.is_error,
            content: response
                .content
                .map(|c| serde_json::to_value(c).unwrap_or(serde_json::Value::Null)),
            ui_diffs: response.ui_diffs,
            error: response.error,
            advisory: response.advisory,
        };
    }

    // === ACTUAL EDIT MODE ===

    // Construct WriteFileArgs
    let write_args = WriteFileArgs {
        path,
        content: outcome.content,
        overwrite: true, // ALWAYS overwrite here, as edit_file logic handles the merge
        append: false,
    };

    let mut response = write_file_as(root, write_args, journal, provenance);
    response.advisory.extend(advisories);

    // Generate Visual UI Diff (only if write_file didn't already produce one)
    // write_file generates its own diff; we add one only if write_file's path didn't produce a diff
    if response.ui_diffs.is_empty() {
        let diff = unified_diff(content, &final_content, &path_display);
        if !diff.is_empty() {
            response.ui_diffs.push(format!("```diff\n{}\n```", diff));
        }
    }

    // Agent-addressed diff: by default only when a heuristic changed
    // something the agent didn't author.
    // heuristic changed something the agent didn't author. The session
    // `diffs` mode at the server layer can widen (always) or drop (never).
    if !response.is_error && !outcome.heuristics_triggered.is_empty() {
        response.advisory.push(diff_advisory(
            &outcome.heuristics_triggered,
            &response.ui_diffs.clone(),
        ));
    }

    // Convert to generic Response for return
    IvaldiResponse {
        is_error: response.is_error,
        content: response
            .content
            .map(|c| serde_json::to_value(c).unwrap_or(serde_json::Value::Null)),
        ui_diffs: response.ui_diffs,
        error: response.error,
        advisory: response.advisory,
    }
}
