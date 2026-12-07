mod commit;
mod support;
use commit::commit_outcome;
pub use support::{DIFF_ADVISORY_REF, agent_diff_advisory};
use support::{
    build_selector, cap_diff, diff_advisory, heuristic_advisories, rich_error_response,
    site_advisories, unified_diff,
};

use super::types::{EditFileArgs, EditFilesArgs, WriteFileArgs};
use super::write::write_file_as;
use crate::IvaldiResponse;
use crate::ast_edit::{ResolvedEdit, apply_edits, resolve_edit};
use crate::error::IvaldiError;
use crate::undo::{Journal, types::Provenance};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use vecdb_common::FileType;

/// Edit a file surgically (The Scalpel).
///
/// If `preview: true` is set in args, returns EditPreview with diff without applying changes.
pub async fn edit_file(
    root: &Path,
    args: EditFileArgs,
    journal: &Journal,
) -> IvaldiResponse<serde_json::Value> {
    // 1. Read current content
    let content = match fs::read_to_string(&args.path) {
        Ok(c) => c,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };

    let selector = match build_selector(&args) {
        Ok(s) => s,
        Err(e) => return IvaldiResponse::from_error(e),
    };

    // 2. Perform Edit with Crime Scene error handling
    let file_type = FileType::from_path(&args.path);
    let outcome =
        match crate::ast_edit::edit_content(&content, file_type, selector, &args.replacement).await
        {
            Ok(o) => o,
            Err(rich_error) => return rich_error_response(&args.path, rich_error),
        };
    let provenance = Provenance::tool("edit_file")
        .with_selector(outcome.selector_kinds())
        .with_params(&args);
    commit_outcome(
        root,
        args.path,
        &content,
        outcome,
        args.preview,
        journal,
        provenance,
    )
}

/// Apply already-resolved edits to `path` (whose current bytes are
/// `content`) through the same write/journal/diff/advisory path as
/// `edit_file`, journaled as `tool` with `params` (the tool's arguments).
/// Used by the semantic tools (toggle_checkbox, append_to_section) that
/// resolve their own byte spans.
pub fn apply_resolved(
    root: &Path,
    tool: &str,
    params: serde_json::Value,
    path: PathBuf,
    content: &str,
    edits: Vec<ResolvedEdit>,
    journal: &Journal,
) -> IvaldiResponse<serde_json::Value> {
    let sites = edits.iter().map(|e| e.site()).collect();
    let selector_kinds: Vec<&'static str> = edits.iter().map(|e| e.selector_kind).collect();
    let (new_content, heuristics_triggered) = match apply_edits(content, edits) {
        Ok(applied) => applied,
        Err(rich_error) => return rich_error_response(&path, rich_error),
    };
    let outcome = crate::ast_edit::EditOutcome {
        content: new_content,
        heuristics_triggered,
        sites,
        selector_kinds,
    };
    let provenance = Provenance::tool(tool)
        .with_selector(outcome.selector_kinds())
        .with_params(&params);
    commit_outcome(root, path, content, outcome, false, journal, provenance)
}

/// Transactional multi-file edit with resolve-then-apply semantics:
///
/// 1. RESOLVE: every selector is evaluated against the ORIGINAL buffer of its
///    file — never a partially-edited one. Any failure refuses the whole
///    batch before a single byte is written.
/// 2. APPLY: per file, edits apply in one pass descending by offset, so an
///    applied edit cannot shift the addressing of another. Overlapping edits
///    are a hard error.
/// 3. COMMIT: files are written with journal backing; a write failure rolls
///    back the files already written. Each file is one undoable operation.
pub async fn edit_files(
    root: &Path,
    args: EditFilesArgs,
    journal: &Journal,
) -> IvaldiResponse<Vec<PathBuf>> {
    // PREVIEW: the batch is atomic, so it is previewed whole or written whole.
    // Each edit is an EditFileArgs and carries its own `preview`; it used to be
    // ignored here, so an all-preview batch wrote every file and answered
    // exactly like a preview. Mixed flags have no honest meaning — refuse.
    let previews = args.edits.iter().filter(|e| e.preview).count();
    if previews > 0 && previews < args.edits.len() {
        let flagged: Vec<String> = args
            .edits
            .iter()
            .enumerate()
            .filter(|(_, e)| e.preview)
            .map(|(i, _)| format!("#{}", i + 1))
            .collect();
        return IvaldiResponse::error(
            "invalid_arg",
            format!(
                "Batch mixes preview: true ({}) with preview: false. A batch applies atomically, so preview all of its edits or none. Nothing was written.",
                flagged.join(", ")
            ),
        );
    }
    let preview = previews > 0;

    // PHASE 1: RESOLVE against original buffers
    let mut originals: HashMap<PathBuf, String> = HashMap::new();
    let mut resolved_by_file: HashMap<PathBuf, Vec<ResolvedEdit>> = HashMap::new();
    let mut unique_paths: Vec<PathBuf> = Vec::new();
    let mut heuristics_triggered: Vec<String> = Vec::new();
    let mut sites: Vec<crate::ast_edit::EditSite> = Vec::new();

    // `index` is 1-based: it only ever names an edit to a person ("edit #2"
    // is the second edit). The 0-based loop index sent agents to fix the
    // edit before the one that failed.
    for (index, edit_arg) in (1..).zip(args.edits.iter()) {
        let content = if let Some(existing) = originals.get(&edit_arg.path) {
            existing.clone()
        } else {
            let disk_content = match fs::read_to_string(&edit_arg.path) {
                Ok(c) => c,
                Err(e) => {
                    return IvaldiResponse::error(
                        "read_error",
                        format!(
                            "Edit #{} failed to read {}: {}. Nothing was written.",
                            index,
                            edit_arg.path.display(),
                            e
                        ),
                    );
                }
            };
            unique_paths.push(edit_arg.path.clone());
            originals.insert(edit_arg.path.clone(), disk_content.clone());
            disk_content
        };

        let selector = match build_selector(edit_arg) {
            Ok(s) => s,
            Err(e) => {
                return IvaldiResponse::error(
                    "invalid_arg",
                    format!(
                        "Edit #{} ({}) invalid: {}. Nothing was written.",
                        index,
                        edit_arg.path.display(),
                        e
                    ),
                );
            }
        };

        let file_type = FileType::from_path(&edit_arg.path);
        match resolve_edit(&content, file_type, selector, &edit_arg.replacement).await {
            Ok(resolved) => {
                sites.push(resolved.site());
                resolved_by_file
                    .entry(edit_arg.path.clone())
                    .or_default()
                    .push(resolved);
            }
            Err(rich_error) => {
                let mut response: IvaldiResponse<Vec<PathBuf>> =
                    rich_error_response(&edit_arg.path, rich_error);
                response.advisory.push(crate::AdvisoryMessage::tool_warn(format!(
                    "Batch refused at edit #{}. ({}). Selectors resolve against the original files; nothing was written.",
                    index,
                    edit_arg.path.display()
                )));
                return response;
            }
        }
    }

    // PHASE 2: APPLY per file (descending offsets, overlap check)
    let mut new_contents: HashMap<PathBuf, String> = HashMap::new();
    let mut kinds_by_file: HashMap<PathBuf, String> = HashMap::new();
    for (path, edits) in &resolved_by_file {
        let mut kinds: Vec<&str> = Vec::new();
        for e in edits {
            if !kinds.contains(&e.selector_kind) {
                kinds.push(e.selector_kind);
            }
        }
        kinds_by_file.insert(path.clone(), kinds.join(","));
    }
    for path in &unique_paths {
        let original = originals
            .get(path)
            .expect("original recorded for every unique path");
        let edits = resolved_by_file.remove(path).unwrap_or_default();
        match apply_edits(original, edits) {
            Ok((content, heuristics)) => {
                heuristics_triggered.extend(heuristics);
                new_contents.insert(path.clone(), content);
            }
            Err(rich_error) => {
                let mut response: IvaldiResponse<Vec<PathBuf>> =
                    rich_error_response(path, rich_error);
                response
                    .advisory
                    .push(crate::AdvisoryMessage::tool_warn(format!(
                        "Batch refused while combining edits to {}. Nothing was written.",
                        path.display()
                    )));
                return response;
            }
        }
    }

    // One diff per changed file, original vs combined result.
    let batch_diffs: Vec<String> = unique_paths
        .iter()
        .filter_map(|path| {
            let (orig, new) = (originals.get(path)?, new_contents.get(path)?);
            let diff = unified_diff(orig, new, &path.display().to_string());
            (!diff.is_empty()).then(|| format!("```diff\n{}\n```", diff))
        })
        .collect();

    // PREVIEW ends here: everything resolved and combined in memory, nothing
    // written, nothing journaled. The agent asked to see the change, so the
    // diff is addressed to it unconditionally — not heuristic-gated, and not
    // tagged as the session-mode diff (edit_file's preview carries its diff in
    // the content, which `diffs: never` never strips; this is the batch's
    // equivalent).
    if preview {
        let mut response = IvaldiResponse::success(unique_paths.clone());
        response.advisory.push(crate::AdvisoryMessage::tool_info(
            "PREVIEW MODE: No changes written. Set preview:false on every edit to apply.",
        ));
        response
            .advisory
            .extend(heuristic_advisories(&heuristics_triggered));
        response.advisory.extend(site_advisories(&sites));
        if !batch_diffs.is_empty() {
            let capped: Vec<String> = batch_diffs.iter().map(|d| cap_diff(d)).collect();
            response
                .advisory
                .push(crate::AdvisoryMessage::tool_info(serde_json::json!({
                    "note": "Preview: the change this batch would make. Nothing was written.",
                    "diff": capped.join("\n"),
                })));
        }
        response.ui_diffs = batch_diffs;
        return response;
    }

    // PHASE 3: COMMIT (Write with Rollback)
    let mut success_paths = Vec::new();
    let mut undo_count = 0;
    let mut validation_error = None;

    for path in &unique_paths {
        let content = new_contents
            .get(path)
            .expect("new content computed for every unique path");
        // The event records this file's own edits, not the whole batch.
        let own_edits: Vec<&EditFileArgs> = args.edits.iter().filter(|e| &e.path == path).collect();
        let resp = write_file_as(
            root,
            WriteFileArgs {
                path: path.clone(),
                content: content.clone(),
                overwrite: true,
                append: false,
            },
            journal,
            Provenance::tool("edit_files")
                .with_selector(kinds_by_file.get(path).cloned().unwrap_or_default())
                .with_params(&own_edits),
        );

        if resp.is_error {
            validation_error = Some(format!("Write failed: {:?}", resp.error));
            break;
        }
        if let Some(path) = resp.content {
            success_paths.push(path);
            undo_count += 1;
        } else {
            validation_error = Some("Write succeeded but returned no path".to_string());
            break;
        }
    }

    // ROLLBACK (If needed): from the bytes this batch read, so a file with
    // no snapshot (git-ignored) is restored too, each as a journaled undo.
    if let Some(err) = validation_error {
        let mut rolled_back = 0usize;
        let mut rollback_failures = Vec::new();
        for written in &success_paths {
            let Some(original) = originals.get(written) else {
                continue;
            };
            match crate::undo::restore_original(written, original, journal) {
                Ok(()) => rolled_back += 1,
                Err(e) => rollback_failures.push(format!("{}: {}", written.display(), e)),
            }
        }
        let mut message = format!(
            "Transaction aborted. Rolled back {} of {} written file(s). Cause: {}",
            rolled_back, undo_count, err
        );
        if !rollback_failures.is_empty() {
            message.push_str(&format!(
                " Rollback failed for: {}",
                rollback_failures.join("; ")
            ));
        }
        return IvaldiResponse::error("transaction_failed", message);
    }

    // Generate UI Diffs for the transaction
    let mut response = IvaldiResponse::success(success_paths);
    response
        .advisory
        .extend(heuristic_advisories(&heuristics_triggered));
    response.advisory.extend(site_advisories(&sites));
    response.ui_diffs = batch_diffs;

    // Agent-addressed diff, heuristic-gated (see edit_file)
    if !heuristics_triggered.is_empty() && !response.ui_diffs.is_empty() {
        response.advisory.push(diff_advisory(
            &heuristics_triggered,
            &response.ui_diffs.clone(),
        ));
    }

    response
}
