use super::backup::{create_backup, sha256_digest};
use super::types::WriteFileArgs;
use crate::error::IvaldiError;
use crate::undo::{
    Journal, state_dir,
    types::{ActionType, JournalEntry, Provenance, SkipReason, Snapshot},
};
use crate::{AdvisoryMessage, IvaldiResponse};
use std::fs;
use std::path::{Path, PathBuf};

/// Content identical to the file: nothing is written, backed up or journaled,
/// so the agent's next `undo` still reverts its last real change.
fn unchanged(path: PathBuf, mut advisories: Vec<AdvisoryMessage>) -> IvaldiResponse<PathBuf> {
    advisories.push(AdvisoryMessage::tool_info(serde_json::json!({
        "unchanged": true,
        "note": "The new content is identical to the file. Nothing was written or journaled; undo is unaffected."
    })));
    IvaldiResponse::success_with_advisory(path, advisories)
}

/// The write_file tool: journal entries carry `tool: write_file` and the
/// call's arguments.
pub fn write_file(root: &Path, args: WriteFileArgs, journal: &Journal) -> IvaldiResponse<PathBuf> {
    let provenance = Provenance::tool("write_file").with_params(&args);
    write_file_as(root, args, journal, provenance)
}

/// Write on behalf of another tool (edit_file, rename_symbol, …): the journal
/// entry names that tool and its selector kind, so the journal alone can say
/// which tool and which addressing mode produced an edit.
pub fn write_file_as(
    root: &Path,
    args: WriteFileArgs,
    journal: &Journal,
    provenance: Provenance,
) -> IvaldiResponse<PathBuf> {
    // 0. The two flags are opposite instructions; both together used to
    // append silently because the append branch was checked first.
    if args.overwrite && args.append {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
            "overwrite and append are mutually exclusive: overwrite replaces the file, append adds to its end — set exactly one".into(),
        ));
    }
    // The journal records absolute paths: the server resolves every path
    // before dispatch, the CLI passes what the user typed relative to its
    // root (the cwd), and undo's containment check compares against the
    // root.
    let path = if args.path.is_absolute() {
        args.path.to_path_buf()
    } else {
        root.join(&args.path)
    };
    let content = &args.content;

    // Prepare content (may be modified if append mode)
    let final_content: String;

    // 1. Determine Target & Actions
    let target_path = path.clone();
    let mut backup_ref: Option<PathBuf> = None;
    let mut checksum_before: Option<String> = None;
    let mut action_type = ActionType::Create; // Default
    let mut original_content = String::new();

    // 2. THE SNAPSHOT GATE. A git-ignored path (secrets, local state,
    // build output) or a path outside the project is journaled as an event
    // but never copied into `.ivaldi/backups/`, and its parameters are
    // hashed. Everything else is snapshotted so undo can restore it.
    let skip_reason = if state_dir::is_git_ignored(&target_path) {
        Some(SkipReason::GitIgnored)
    } else if !target_path.starts_with(root) {
        Some(SkipReason::OutsideProject)
    } else {
        None
    };
    let mut advisories = Vec::new();
    if let Some(reason) = skip_reason {
        advisories.push(AdvisoryMessage::tool_warn(serde_json::json!({
            "snapshot_skipped": target_path.display().to_string(),
            "reason": match reason {
                SkipReason::GitIgnored => "git ignores this path",
                SkipReason::OutsideProject => "the path is outside the project root",
            },
            "note": "The write is journaled (parameters hashed) but no backup copy is kept, so undo cannot restore this file. Ignored paths are where secrets and local state live; ivaldi never copies them into .ivaldi/backups/.",
        })));
    }
    // A pre-write copy needs the original to hash; for a skipped snapshot
    // the hash is still recorded (a hash is not content).
    let take_snapshot = |original: &[u8]| -> Result<(Option<PathBuf>, String), IvaldiError> {
        if skip_reason.is_some() {
            return Ok((None, sha256_digest(original)));
        }
        create_backup(root, &target_path)
            .map(|(bp, checksum)| (Some(bp), checksum))
            .map_err(|e| IvaldiError::Internal(format!("Backup failed: {}", e)))
    };

    if target_path.exists() {
        let should_fail_on_collision = !args.overwrite && !args.append;

        if should_fail_on_collision {
            // THE HAMMER SAFETY: Fail if ambiguous
            return IvaldiResponse::from_error(IvaldiError::WriteCollision(format!(
                "File '{}' exists. Set 'overwrite: true' to destroy or 'append: true' to concatenate.",
                target_path.display()
            )));
        }

        if args.append {
            // SAFE APPEND MODE (cat >>)
            action_type = ActionType::Update;

            let existing_content = match fs::read_to_string(&target_path) {
                Ok(c) => c,
                Err(e) => {
                    return IvaldiResponse::error(
                        "read_error",
                        format!("Failed to read existing file for append: {}", e),
                    );
                }
            };
            original_content = existing_content.clone();
            if content.is_empty() {
                return unchanged(target_path, advisories);
            }

            // Count lines before append
            let lines_before = existing_content.lines().count();
            let bytes_before = existing_content.len();

            // Snapshot (or hash only) before modifying
            match take_snapshot(existing_content.as_bytes()) {
                Ok((bp, checksum)) => {
                    backup_ref = bp;
                    checksum_before = Some(checksum);
                }
                Err(e) => return IvaldiResponse::from_error(e),
            }

            // Combine existing + new content
            final_content = format!("{}{}", existing_content, content);

            // ADVISORY (The Coaching Channel):
            advisories.push(AdvisoryMessage::tool_info(format!(
                "Appended to end. Original: {} lines, {} bytes.",
                lines_before, bytes_before
            )));
        } else {
            // OVERWRITE MODE (The Hammer - cat >)
            // Agent explicitly asked to destroy the file contents and write fresh.
            action_type = ActionType::Update;
            let original_bytes = fs::read(&target_path).ok();
            if original_bytes.as_deref() == Some(content.as_bytes()) {
                return unchanged(target_path, advisories);
            }
            let original_raw = original_bytes.unwrap_or_default();
            original_content = String::from_utf8(original_raw.clone()).unwrap_or_default();

            // Snapshot (or hash only)
            match take_snapshot(&original_raw) {
                Ok((bp, checksum)) => {
                    backup_ref = bp;
                    checksum_before = Some(checksum);
                }
                Err(e) => return IvaldiResponse::from_error(e),
            }

            final_content = content.to_string();
        }
    } else {
        // File doesn't exist, create new
        final_content = content.to_string();
    }

    // 2. Atomic write onto the real file (through symlinks), mode preserved.
    let checksum_after = sha256_digest(final_content.as_bytes());
    let written = super::atomic::resolve_write_target(&target_path)
        .and_then(|real| super::atomic::persist(&real, final_content.as_bytes()));
    match written {
        Ok(kept) => advisories.extend(kept),
        Err(io_err) => {
            if let Some(adv) = crate::heuristics::PermissionFixer::apply(&target_path, &io_err) {
                return IvaldiResponse::from_error(IvaldiError::Io(io_err)).with_advisory(adv);
            }
            return IvaldiResponse::from_error(IvaldiError::Io(io_err));
        }
    }

    // HEURISTICS: Syntax Guard (the only place it runs for a write)
    if let Some(adv) = crate::heuristics::SyntaxGuard::apply(&target_path) {
        advisories.push(adv);
    }

    // 3. Journal: the event — what happened, with what parameters, against
    // what — with the snapshot state and hashed parameters when skipped.
    let mut entry = JournalEntry::new(action_type.clone(), target_path.clone());
    entry.checksum_before = checksum_before;
    entry.checksum_after = Some(checksum_after);
    entry.snapshot = match (skip_reason, &entry.backup_ref, action_type) {
        (Some(reason), _, _) => Snapshot::Skipped { reason },
        (None, _, ActionType::Create) => Snapshot::NotNeeded,
        _ => Snapshot::Taken,
    };
    entry.backup_ref = backup_ref;
    entry.actor = Some("agent-mcp".to_string()); // Hardcoded for now as author removed from args
    entry.tool = provenance.tool;
    entry.selector = provenance.selector;
    entry.redacted = skip_reason.is_some() && provenance.params.is_some();
    entry.params = provenance.params.map(|p| {
        if skip_reason.is_some() {
            state_dir::redact(&p)
        } else {
            p
        }
    });

    if let Err(e) = journal.append(&entry) {
        // Write succeeded but journal failed. Warn but don't fail operation?
        // "Silence is Deadly" - we should probably error or at least STRONG warn.
        // Since the file IS written, returning Error implies simple retry might duplicate sidecars.
        // Let's returns Success but with Critical Advisory?
        // Or just fail. Journal failure is critical for Undo.
        // Ideally we'd rollback. But let's error for now.
        return IvaldiResponse::from_error(IvaldiError::Journal(format!(
            "Write succeeded but journal failed: {}",
            e
        )));
    }

    let mut response = IvaldiResponse::success_with_advisory(target_path, advisories);

    // 4. Generate Visual UI Diff
    let diff = similar::TextDiff::from_lines(&original_content, &final_content);
    let unified_diff = diff
        .unified_diff()
        .context_radius(3)
        .header(&path.display().to_string(), &path.display().to_string())
        .to_string();
    if !unified_diff.is_empty() {
        response
            .ui_diffs
            .push(format!("```diff\n{}\n```", unified_diff));
    }

    response
}
