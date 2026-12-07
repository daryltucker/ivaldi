use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use super::conversation::ConversationContext;

/// Core session data structure
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Session {
    /// Unique identifier
    pub id: String,

    /// `./` — where the client opened us (the server process cwd), unless
    /// `session_init` or `initializationOptions.project_root` said otherwise.
    /// Every relative tool path joins this and nothing else.
    pub cwd: PathBuf,

    /// Where `.ivaldi/` lives (journal, backups, named-session state): the
    /// IDE's `initializationOptions.project_root`, else the process cwd.
    /// Never discovered by walking up, never `None`. Also the
    /// containment ceiling when `IVALDI_ROOT` is unset.
    pub project_root: PathBuf,

    /// Timestamps
    pub created_at: DateTime<Utc>,
    pub last_active: DateTime<Utc>,

    /// Conversations within this session (chat-level contexts)
    #[serde(default)]
    pub conversations: HashMap<String, ConversationContext>,

    /// Additional metadata
    #[serde(default)]
    pub metadata: SessionMetadata,
}

/// When the AGENT sees edit diffs. The human/UI always sees them
/// (`ui_diffs`, MCP audience "user"); this controls the agent-addressed copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum DiffMode {
    /// Diff advisory on every real edit
    Always,
    /// Diff advisory only when a heuristic changed something the agent didn't
    /// author (indentation healing, anchor trimming, …) — the default: a
    /// deviation from the request is the duplicated-code early warning.
    #[default]
    Heuristic,
    /// No agent-addressed diffs (UI copy still emitted)
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, JsonSchema)]
pub struct SessionMetadata {
    /// Human-friendly name
    pub label: Option<String>,

    /// Tags for categorization
    #[serde(default)]
    pub tags: Vec<String>,

    /// Agent-visible edit-diff mode (default: heuristic)
    #[serde(default)]
    pub diffs: DiffMode,

    /// Recent files for smart suggestions (LRU cache, max 100)
    #[serde(default)]
    pub recent_files: VecDeque<PathBuf>,

    /// Paths to the project's .agentignore files
    #[serde(default, alias = "aiignore_patterns")]
    pub agentignore_patterns: Vec<String>,
}

/// Named sessions of one project, serialized to `<project_root>/.ivaldi/session.toml`
/// (session state is project state, not global config).
#[derive(Debug, Serialize, Deserialize, Default)]
pub struct SessionStore {
    pub sessions: std::collections::HashMap<String, Session>,
}

// --- Argument Structs for MCP Tools ---

/// Arguments for the session_init tool
///
/// **Behavior**: Names the current work and persists it in this project's `.ivaldi/session.toml`, or reattaches a named session. Optionally moves `./` (the base for relative paths) to another directory inside the root.
/// **Usage**: Call this to keep labels/tags/diff mode across restarts, or to work from a subdirectory. Without it, `./` is where the client was opened.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionInitArgs {
    /// Unique identifier
    pub id: String,

    /// Optional new `./` for relative paths. Must be inside the root (IVALDI_ROOT, else the project root). Omit to keep the current `./` (a reattached session keeps the `./` it was given).
    pub cwd: Option<PathBuf>,

    /// Whether to create a new session if it doesn't exist. Default: true.
    #[serde(default = "default_true")]
    pub auto_create: bool,
}

/// Arguments for the session_list tool
///
/// **Behavior**: Lists this project's named sessions (from `.ivaldi/session.toml`). Unnamed sessions are in-memory only and never listed.
/// **Usage**: Use to discover previous work contexts or resume an existing session.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionListArgs {}

/// Arguments for `session_get`
///
/// **Behavior**: Retrieves details for a specific session or the current one. **Returns**: Metadata, active headers, and stats. **Usage**: Use to verify current context or inspect another session's state.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionGetArgs {
    /// Optional ID. If omitted, returns current session.
    pub id: Option<String>,
}

/// Arguments for the session_update tool
///
/// **Behavior**: Updates metadata for the current session.
/// **Usage**: Use to add tags, change labels, or update status during a task.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SessionUpdateArgs {
    /// New human-readable label
    pub label: Option<String>,
    /// Tags to ADD to the session
    pub add_tags: Option<Vec<String>>,
    /// Tags to REMOVE from the session
    pub remove_tags: Option<Vec<String>>,
    /// Agent-visible edit-diff mode: "always" | "heuristic" (default) | "never".
    /// The human/UI copy of the diff is always emitted regardless.
    pub diffs: Option<DiffMode>,
}

fn default_true() -> bool {
    true
}
