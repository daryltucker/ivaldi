//! # Journal Types
//!
//! ## PURPOSE
//! Defines the immutable events recorded in the append-only journal.
//!
//! ## PHILOSOPHY
//! - **Immutable**: Once written, an entry is never changed.
//! - **Append-Only**: History only moves forward.
//! - **Complete**: Contains enough info to reverse the operation.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

/// Unique identifier for a journal entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct OpId(pub Uuid);

impl OpId {
    pub fn new() -> Self {
        OpId(Uuid::new_v4())
    }
}

impl Default for OpId {
    fn default() -> Self {
        Self::new()
    }
}

/// The type of operation performed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionType {
    /// File was created
    Create,
    /// File was modified (overwritten)
    Update,
    /// File was deleted
    Delete,
    /// File was moved/renamed
    Move,
    /// An undo operation (restoring a previous state)
    Undo,
    /// A command ran (`run_command`): an event, never an undoable file
    /// operation. `path` is the working directory it ran in.
    Exec,
}

/// Whether a pre-write copy of the file was kept for undo.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Snapshot {
    /// A copy is in `.ivaldi/backups/` (`backup_ref`). The default when a
    /// journal line predates this field: every old line had one.
    #[default]
    Taken,
    /// Nothing to copy (a create) — undo deletes the file.
    NotNeeded,
    /// Deliberately not copied; undo reports the entry and leaves the
    /// file alone.
    Skipped { reason: SkipReason },
}

/// Why a snapshot was not taken.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// git ignores the path: that is where secrets, local state and build
    /// output live, and ivaldi never copies them into `.ivaldi/backups/`.
    GitIgnored,
    /// The path is outside the project root; undo never reaches there.
    OutsideProject,
}

/// A single entry in the operation journal.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JournalEntry {
    /// Unique ID for this operation
    pub id: OpId,

    /// When it happened
    pub timestamp: DateTime<Utc>,

    /// What kind of action
    pub action: ActionType,

    /// The primary file affected
    pub path: PathBuf,

    /// If moved, the destination (or source? usually dest for the record)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destination: Option<PathBuf>,

    /// Checksum of file BEFORE operation (SHA-256 hex)
    /// None if file didn't exist (Create)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum_before: Option<String>,

    /// Checksum of file AFTER operation
    /// None if file deleted
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checksum_after: Option<String>,

    /// Path to the backup file containing the "before" state
    /// Critical for Undo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub backup_ref: Option<PathBuf>,

    /// User/Agent who performed the action (optional context)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,

    /// The ivaldi tool that produced this entry (`edit_file`, `write_file`,
    /// `toggle_checkbox`, …) — a journal that
    /// cannot say which tool made a bad edit cannot answer selector questions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,

    /// The selector kind(s) that addressed the edit (`query`,
    /// `query+section`, `anchor`, `grep`, `lines`, `list_item`, `section`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,

    /// Whether a pre-write copy exists for undo (see [`Snapshot`]).
    #[serde(default)]
    pub snapshot: Snapshot,

    /// The tool call's arguments — what happened, with what, against
    /// what. For a git-ignored target every string leaf is replaced by
    /// `{bytes, sha256}` (`redacted: true`): the event is kept, the
    /// content is not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,

    /// `params` had its string values hashed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

impl JournalEntry {
    pub fn new(action: ActionType, path: PathBuf) -> Self {
        Self {
            id: OpId::new(),
            timestamp: Utc::now(),
            action,
            path,
            destination: None,
            checksum_before: None,
            checksum_after: None,
            backup_ref: None,
            actor: None,
            tool: None,
            selector: None,
            snapshot: Snapshot::NotNeeded,
            params: None,
            redacted: false,
        }
    }
}

/// Who asked for a write: the tool, the selector kind it used and the
/// arguments it was called with. Recorded on the journal entry so
/// forensics never needs a transcript DB again.
#[derive(Debug, Clone, Default)]
pub struct Provenance {
    pub tool: Option<String>,
    pub selector: Option<String>,
    pub params: Option<serde_json::Value>,
}

impl Provenance {
    pub fn tool(tool: &str) -> Self {
        Self {
            tool: Some(tool.to_string()),
            selector: None,
            params: None,
        }
    }
    pub fn with_selector(mut self, selector: impl Into<String>) -> Self {
        self.selector = Some(selector.into());
        self
    }
    /// The tool's arguments as sent (serialized); redaction happens at
    /// write time when the target is git-ignored.
    pub fn with_params<T: serde::Serialize>(mut self, params: &T) -> Self {
        self.params = serde_json::to_value(params).ok();
        self
    }
}
