use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Arguments for the write_file tool
///
/// **Behavior**: Writes full content to a file. Atomic and journaled; a
/// file git does not ignore is backed up first so `undo` can restore it.
/// **An existing file is never touched implicitly**: with neither flag the
/// call is refused (`collision_error`, naming the file). `overwrite: true`
/// replaces it; `append: true` adds to its end; both together are refused
/// (`invalid_arg`). A new file needs no flag.
/// **Safety**:
/// - **Backup First**: the original is copied to `.ivaldi/backups/` unless
///   git ignores the path (then the write is journaled without a copy and
///   an advisory says so).
/// - **Advisory Richness**: an append reports the original line/byte count.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteFileArgs {
    /// Path to the file to write
    pub path: PathBuf,

    /// Content to write
    pub content: String,

    /// Replace an existing file (default: false). Mutually exclusive with `append`.
    #[serde(default = "default_false")]
    pub overwrite: bool,

    /// Add to the end of an existing file (default: false). Mutually exclusive with `overwrite`.
    #[serde(default = "default_false")]
    pub append: bool,
}

/// Arguments for the edit_file tool
///
/// **Behavior**: Surgically modifies content using selectors.
/// **Selectors (Exactly one required)**:
/// - `query`: `vecq` query string for AST node matching.
/// - `anchor`: Literal text (multi-line supported) that must appear exactly
///   once in the file; replaced verbatim. Parser-independent and whitespace-exact.
/// - `grep`: Regex pattern for matching a single line.
/// - `from_line`/`to_line`: Exact 1-indexed line range.
///
/// **Safety**:
/// - **AST-First**: Nodes are more stable than lines for source code.
/// - **Uniqueness**: `anchor` and `query` refuse ambiguous matches, listing
///   each site with surrounding context.
/// - **Failure Context**: every refusal includes the actual source lines
///   around the best candidate, so the retry needs no re-read.
/// - **Pre-flight Logic**: Heuristics check for git-ignore and syntax errors.
///
/// **Preview Mode**: Set `preview: true` to see the diff without applying changes.
///
/// **Usage**: Use to modify specific parts of a file without rewriting the whole content.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFileArgs {
    /// Path to the file to edit
    pub path: PathBuf,

    /// Replacement content
    pub replacement: String,

    /// vecq query selector (AST) (e.g., .functions[], .classes[], .structs[], .imports[], .list_items[])
    pub query: Option<String>,

    /// Markdown only: restrict `query` to the elements directly under this
    /// heading path, outermost first (e.g. `["Title", "Tasks"]`). Refused
    /// with the real paths when it matches no heading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Vec<String>>,

    /// Literal anchor selector: exact text to replace (must occur exactly once).
    /// Whitespace matters — copy the text verbatim from the file.
    pub anchor: Option<String>,

    /// Regex line matching selector
    pub grep: Option<String>,

    /// Start line (1-indexed)
    pub from_line: Option<usize>,

    /// End line (1-indexed)
    pub to_line: Option<usize>,

    /// Preview mode: if true, returns diff without applying changes
    #[serde(default)]
    pub preview: bool,
}

/// Arguments for the edit_files tool
///
/// **Behavior**: Transactional multi-file edit with **resolve-then-apply**
/// semantics: every selector (including line numbers) is resolved against the
/// ORIGINAL file content, then all edits apply in one pass. An earlier edit
/// can never shift the line numbers of a later one.
/// **Safety**:
/// - Atomic: any missing/ambiguous selector refuses the whole batch — nothing is written.
/// - Overlapping edits to the same region are a hard error.
/// - Journaled per file: each written file is one undoable operation.
///
/// **Preview**: set `preview: true` on every edit to get each file's combined diff with nothing written or journaled. A batch is previewed or applied whole: mixing `preview: true` and `false` is refused.
///
/// **Usage**: Use when a change spans multiple files, or multiple regions of one file — line-addressed multi-edits to the same file are safe here.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFilesArgs {
    pub edits: Vec<EditFileArgs>,
}

/// Where a rename applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum RenameScope {
    /// The one file at `path`: its definition and every reference in it.
    #[default]
    File,
    /// Every file under the directory (`path` itself, or the directory of
    /// the file at `path`) that defines, calls or imports the symbol.
    Directory,
    /// Every such file under the project root.
    Project,
}

/// Arguments for the rename_symbol tool
///
/// **Behavior**: Renames a symbol — its definition and every reference
/// (call sites, imports) — by name. `scope` is `file` by default: the one
/// file at `path`. `directory` and `project` discover the files with the
/// `trace_symbol` walk (`.agentignore` respected, Markdown/text skipped),
/// rewrite them all or none, and journal each file as one undoable
/// operation. Name-based: vecq has no type information, so a variable
/// sharing a function's name is renamed too (an `also_renamed` advisory
/// says so); string literals and comment trivia are never rewritten.
/// **Symbol Types**: `function`, `variable`, `class`/`struct`, `import`
/// or `any` — a check that such an element carries the name, not a filter.
/// **Safety**: atomic across files with rollback; refused when a file under
/// the scope could not be parsed (a rename it might miss).
///
/// **Usage**: `{ "path": "src/lib.rs", "old_name": "parse", "new_name": "parse_config", "scope": "project" }`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct RenameSymbolArgs {
    /// The file to rename in (`file` scope), or a file/directory that
    /// anchors a `directory`/`project` rename.
    pub path: String,
    /// Current name of the symbol to rename
    pub old_name: String,
    /// New name for the symbol
    pub new_name: String,
    /// Optional: the kind the symbol must have (function, variable, class,
    /// struct, import); refused when no such element carries the name.
    pub symbol_type: Option<String>,
    /// `file` (default), `directory` or `project`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<RenameScope>,
}

fn default_false() -> bool {
    false
}

/// Result of a preview edit - shows what would change without applying.
/// The diff appears once for the agent (here) and once for the user
/// (`ui_diffs`, audience-tagged); the 500-character before/after previews
/// an earlier version also carried repeated what the diff already said.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct EditPreview {
    /// Path to the file that would be edited
    pub path: PathBuf,
    /// The unified diff that would be applied
    pub diff: String,
    /// Lines the edit adds (hunk lines, headers excluded)
    pub lines_added: usize,
    /// Lines the edit removes
    pub lines_removed: usize,
    /// The larger of added/removed: "N lines changed"
    pub lines_changed: usize,
    /// Heuristics that would be applied
    pub heuristics_triggered: Vec<String>,
}
