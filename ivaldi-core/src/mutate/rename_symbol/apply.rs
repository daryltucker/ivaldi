//! Apply a rename plan: write every planned file, or roll all of them back.

use super::{FileRename, RenamePlan, RenameResult};
use crate::advisory::AdvisoryMessage;
use crate::mutate::types::{RenameScope, RenameSymbolArgs, WriteFileArgs};
use crate::mutate::write::write_file_as;
use crate::response::IvaldiResponse;
use crate::undo::{Journal, types::Provenance};
use std::path::Path;

/// Write every planned file, journaled per file; a failure rolls the
/// written ones back and nothing stays half-renamed.
pub fn apply(
    root: &Path,
    args: &RenameSymbolArgs,
    plan: RenamePlan,
    journal: &Journal,
) -> IvaldiResponse<RenameResult> {
    let scope_name = match plan.scope {
        RenameScope::File => "file",
        RenameScope::Directory => "directory",
        RenameScope::Project => "project",
    };
    let mut written = 0usize;
    let mut files = Vec::with_capacity(plan.files.len());
    let mut ui_diffs = Vec::new();
    let mut advisories = plan.advisories;
    let mut failure: Option<String> = None;
    for file in &plan.files {
        let resp = write_file_as(
            root,
            WriteFileArgs {
                path: file.path.clone(),
                content: file.content.clone(),
                overwrite: true,
                append: false,
            },
            journal,
            Provenance::tool("rename_symbol")
                .with_selector(scope_name)
                .with_params(args),
        );
        if resp.is_error {
            failure = Some(format!(
                "{}: {}",
                file.path.display(),
                resp.error.map(|e| e.message).unwrap_or_default()
            ));
            break;
        }
        written += 1;
        ui_diffs.extend(resp.ui_diffs);
        advisories.extend(resp.advisory);
        files.push(FileRename {
            path: file.path.clone(),
            sites: file.sites,
            method: file.method.to_string(),
        });
    }
    if let Some(cause) = failure {
        // Roll back from the bytes the plan read (no snapshot needed, so a
        // git-ignored file is restored too), each as a journaled undo.
        let mut rolled_back = 0usize;
        for file in plan.files.iter().take(written) {
            if crate::undo::restore_original(&file.path, &file.original, journal).is_ok() {
                rolled_back += 1;
            }
        }
        return IvaldiResponse::error(
            "transaction_failed",
            format!(
                "Rename aborted; rolled back {} of {} written file(s). Cause: {}",
                rolled_back, written, cause
            ),
        );
    }
    let symbols_renamed: usize = files.iter().map(|f| f.sites).sum();
    advisories.push(AdvisoryMessage::tool_info(format!(
        "Renamed '{}' -> '{}' at {} site(s) in {} file(s) (scope: {}; AST-validated replace outside string literals and comment trivia).",
        args.old_name,
        args.new_name,
        symbols_renamed,
        files.len(),
        scope_name
    )));
    let mut response = IvaldiResponse::success_with_advisory(
        RenameResult {
            files_modified: files.len(),
            symbols_renamed,
            files_journaled: files.len(),
            scope: plan.scope,
            files,
        },
        advisories,
    );
    response.ui_diffs = ui_diffs;
    response
}
