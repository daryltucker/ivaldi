//! # The Undo Manager
//!
//! ## PURPOSE
//! Step the project back one file operation: restore the pre-write copy
//! when one exists, say so when it does not, never reach outside the
//! project. Every call consumes exactly one entry so the agent's mental
//! stack and the journal agree.

use super::Journal;
use super::types::{ActionType, JournalEntry, Snapshot};
use crate::error::IvaldiError;
use crate::{AdvisoryMessage, IvaldiResponse};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

/// What one `undo` did.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoResult {
    /// The file the undone operation named.
    pub path: PathBuf,
    pub op_id: String,
    pub action: ActionType,
    /// The file's previous bytes are back on disk (or a created file is gone).
    pub restored: bool,
    /// Why not, when `restored` is false: `not_snapshotted` (git-ignored,
    /// no copy was kept) or `outside_project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub struct Undoer;

impl Undoer {
    /// Undo the last file operation in the journal.
    ///
    /// Why an unrestorable entry is consumed rather than refused or
    /// skipped: refusing would wedge every earlier edit behind one
    /// `.env` write; silently stepping to an older entry is the exact
    /// incident class the design closes (an undo reverting a file the
    /// agent never meant). One call, one entry, reported honestly.
    pub fn undo_last(root: &Path, journal: &Journal) -> IvaldiResponse<UndoResult> {
        let last_entry = match journal.find_last_undoable() {
            Ok(Some(e)) => e,
            Ok(None) => {
                return IvaldiResponse::from_error(IvaldiError::Internal("Nothing to undo".into()));
            }
            Err(e) => return IvaldiResponse::from_error(IvaldiError::Journal(e.to_string())),
        };
        let target_path = last_entry.path.clone();
        let result = |restored: bool, reason: Option<&str>| UndoResult {
            path: target_path.clone(),
            op_id: last_entry.id.0.to_string(),
            action: last_entry.action.clone(),
            restored,
            reason: reason.map(str::to_string),
        };

        // 1. Containment: only inside the project. The journal is pinned
        // to the project root, but a path can arrive from a relocated or
        // hand-edited journal.
        if !inside(root, &target_path) {
            if let Err(e) = log_undo(journal, &target_path) {
                return IvaldiResponse::from_error(e);
            }
            return IvaldiResponse::success(result(false, Some("outside_project"))).with_advisory(
                AdvisoryMessage::tool_warn(serde_json::json!({
                    "undo_not_restored": target_path.display().to_string(),
                    "reason": "outside_project",
                    "note": "The entry named a path outside the project root; undo never writes outside it. The entry is consumed.",
                })),
            );
        }

        // 2. No snapshot was kept (git-ignored target): consume, report,
        // leave the file exactly as it is — a create included.
        if matches!(last_entry.snapshot, Snapshot::Skipped { .. }) {
            if let Err(e) = log_undo(journal, &target_path) {
                return IvaldiResponse::from_error(e);
            }
            return IvaldiResponse::success(result(false, Some("not_snapshotted"))).with_advisory(
                AdvisoryMessage::tool_warn(serde_json::json!({
                    "undo_not_restored": target_path.display().to_string(),
                    "reason": "not_snapshotted",
                    "note": "git ignores this path, so no pre-write copy was kept and the file is left as it is. The entry is consumed; the next undo steps to the operation before it.",
                })),
            );
        }

        // 3. Checksum guard: the file must be as the operation left it.
        if target_path.exists()
            && let Some(expected_hash) = &last_entry.checksum_after
        {
            let current_hash = match calculate_sha256(&target_path) {
                Ok(h) => h,
                Err(e) => return IvaldiResponse::from_error(IvaldiError::Internal(e.to_string())),
            };
            if current_hash != *expected_hash {
                return IvaldiResponse::from_error(IvaldiError::Undo(
                    "File changed since last operation. Aborting undo.".into(),
                ));
            }
        }

        // 4. Restore the copy, or remove a created file.
        if let Some(backup_ref) = &last_entry.backup_ref {
            if !backup_ref.exists() {
                return IvaldiResponse::from_error(IvaldiError::FileNotFound(backup_ref.clone()));
            }
            if let Err(e) = fs::copy(backup_ref, &target_path) {
                return IvaldiResponse::from_error(IvaldiError::Io(e));
            }
        } else if target_path.exists()
            && let Err(e) = fs::remove_file(&target_path)
        {
            return IvaldiResponse::from_error(IvaldiError::Io(e));
        }

        if let Err(e) = log_undo(journal, &target_path) {
            return IvaldiResponse::from_error(e);
        }
        IvaldiResponse::success(result(true, None)).with_advisory(AdvisoryMessage::tool_info(
            format!("Undid action {} ({:?})", last_entry.id.0, last_entry.action),
        ))
    }
}

/// Put `original` back as the bytes of `path` and journal it as an undo.
/// The rollback path for a failed multi-file batch (`edit_files`,
/// `rename_symbol`): it works from the bytes the batch read, so it needs
/// no snapshot and restores git-ignored files too.
pub fn restore_original(path: &Path, original: &str, journal: &Journal) -> Result<()> {
    let real = crate::mutate::atomic::resolve_write_target(path)?;
    crate::mutate::atomic::persist(&real, original.as_bytes())?;
    log_undo(journal, path).map_err(|e| anyhow::anyhow!("{}", e))?;
    Ok(())
}

fn log_undo(journal: &Journal, path: &Path) -> Result<(), IvaldiError> {
    let mut entry = JournalEntry::new(ActionType::Undo, path.to_path_buf());
    entry.actor = Some("undoer".into());
    journal
        .append(&entry)
        .map_err(|e| IvaldiError::Journal(format!("Undo succeeded but logging failed: {}", e)))
}

/// Is `path` at or below `root`, comparing canonical forms when they exist?
fn inside(root: &Path, path: &Path) -> bool {
    let root_c = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let path_c = fs::canonicalize(path).unwrap_or_else(|_| {
        // A deleted (undone create) file: canonicalize its parent.
        path.parent()
            .and_then(|p| fs::canonicalize(p).ok())
            .map(|p| p.join(path.file_name().unwrap_or_default()))
            .unwrap_or_else(|| path.to_path_buf())
    });
    path_c.starts_with(&root_c) || path.starts_with(root)
}

fn calculate_sha256(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(format!("{:x}", hasher.finalize()))
}
