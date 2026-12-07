//! Directory/file analysis over vecq AST — module layout:
//! `dir` (analyze_dir walk + tree build), `file` (analyze_file via vecq with
//! regex fallback for unsupported types), `summary` (shared AST-summary
//! projection, also used by the slice lenses).

mod dir;
mod file;
mod summary;

pub(crate) use summary::{ast_summary_from_json, is_pub, is_undocumented};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Arguments for the analyze_dir tool
///
/// **Behavior**: Provides a high-level summary of a directory's structure and contents.
/// `file_count`, `dir_count`, `total_size_bytes` and `extensions` count what
/// the walk visited within `max_depth` (hidden entries skipped,
/// `.agentignore` honoured) — two calls with different depths count
/// differently, and `tree` (this tool with `with_ast` on) counts the same way.
/// **Usage**: Use to quickly understand the layout of a project or a large subdirectory.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeDirArgs {
    /// Path to analyze (default: ".")
    #[serde(default = "default_root")]
    pub path: PathBuf,
    /// Maximum depth (default: 5)
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
    /// Whether to respect .agentignore (default: true)
    /// .agentignore is a signal-to-noise filter, not a security boundary.
    /// Agents can bypass it with `respect_agentignore: false`.
    #[serde(default = "default_true")]
    pub respect_agentignore: bool,
    /// Whether to annotate each file with AST summary via vecq (default: false for compat).
    #[serde(default = "default_false")]
    pub with_ast: bool,
    /// Whether to enable usage/reference detection (vecq with_usages). Default false.
    #[serde(default = "default_false")]
    pub enable_usages: bool,
}
fn default_root() -> PathBuf {
    PathBuf::from(".")
}
fn default_max_depth() -> usize {
    5
}
fn default_true() -> bool {
    true
}
fn default_false() -> bool {
    false
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AstSummary {
    pub functions: usize,
    pub structs: usize,
    pub enums: usize,
    pub traits: usize,
    pub classes: usize,
    pub imports: usize,
    /// Variables, constants, statics, TOML/YAML entries
    #[serde(default)]
    pub variables: usize,
    pub pub_undocumented: usize,
    /// TODO/FIXME/XXX in element-owned comments (doc comments, comments
    /// between elements); comments inside a body are not scanned.
    pub todos: usize,
    pub lines: usize,
    /// Indentation depth summed over lines (a tab or four spaces is one
    /// level) plus one per line over 80 columns.
    pub complexity: u32,
    /// Markdown counts. Present only for Markdown; a code file's summary
    /// omits them rather than listing five zeros (an all-zero summary reads as
    /// "analysis failed").
    #[serde(default, skip_serializing_if = "is_zero")]
    pub headers: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub list_items: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub code_blocks: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub tables: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub paragraphs: usize,
}
fn is_zero(n: &usize) -> bool {
    *n == 0
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct DirAnalysis {
    pub path: PathBuf,
    pub file_count: usize,
    pub dir_count: usize,
    pub total_size_bytes: u64,
    pub extensions: BTreeMap<String, usize>,
    pub structure: FileNode,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileNode {
    pub name: String,
    pub is_dir: bool,
    pub children: Option<Vec<FileNode>>,
    pub size: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ast: Option<AstSummary>,
}
/// Arguments for the analyze_file tool
///
/// **Behavior**: Performs deep analysis of a single file, extracting symbols (functions, classes) and metadata.
/// `todos` counts TODO/FIXME/XXX in the comments vecq attributes to elements
/// (doc comments and the comments between elements); a comment inside a
/// function body is part of that body and is not scanned — `search_text`
/// finds those. Lists are capped at 50 entries (`truncated` names a cut list
/// with its full size; the counts in `ast` are always complete).
/// **Usage**: Use to understand one file's shape before editing it: what it defines, imports and owes documentation.
///
/// **Examples**:
/// ```json
/// // Analyze a Rust file
/// { "path": "src/main.rs" }
///
/// // Analyze a Markdown file (uses vecq AST parsing)
/// { "path": "README.md" }
///
/// // Analyze with content limit
/// { "path": "src/main.rs", "limit": 5000 }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnalyzeFileArgs {
    pub path: PathBuf,
    /// Maximum content bytes to return (default: 0 = no limit)
    /// Cannot exceed IVALDI_MAX_CONTENT if set.
    #[serde(default)]
    pub limit: usize,
    /// Whether to enable usage/reference detection (vecq with_usages). Default false.
    #[serde(default = "default_false")]
    pub enable_usages: bool,
    /// Whether to include AST summary in response (not serialized, for compat). Default false.
    #[serde(default = "default_false")]
    pub with_ast: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FileAnalysis {
    pub path: PathBuf,
    pub lines: usize,
    pub size_bytes: u64,
    pub complexity_score: u32,
    /// Symbols as written: `fn name` / `def name` / `func name` by language,
    /// `struct`/`enum`/`trait`/`class`/`impl`/`var` prefixes, Markdown
    /// headers and list items verbatim (`## Tasks`, `- [ ] Ship it`).
    pub symbols: Vec<String>,
    pub dependencies: Vec<String>,
    pub todos: Vec<String>,
    /// Lists cut to the 50-entry cap, named with their full size
    /// (`{"symbols": 73}`). Absent when nothing was cut. The counts in
    /// `ast` are always the full counts.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub truncated: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ast: Option<AstSummary>,
}

pub struct Analyzer;
impl Analyzer {
    pub fn analyze_dir(args: AnalyzeDirArgs) -> crate::IvaldiResponse<DirAnalysis> {
        dir::analyze_dir(args)
    }
    pub fn analyze_file(args: AnalyzeFileArgs) -> crate::IvaldiResponse<FileAnalysis> {
        file::analyze_file(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_analyze_file_facade_vecq_and_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rs = dir.path().join("a.rs");
        std::fs::write(&rs, "pub fn one() {}\n").expect("write");
        let response = Analyzer::analyze_file(AnalyzeFileArgs {
            path: rs,
            limit: 0,
            enable_usages: false,
            with_ast: false,
        });
        assert!(!response.is_error, "{:?}", response.error);
        let analysis = response.content.expect("analysis");
        assert_eq!(analysis.ast.expect("ast").functions, 1);

        // Unknown type: regex fallback, no AST — never a guess.
        let xyz = dir.path().join("b.xyz");
        std::fs::write(&xyz, "TODO: something\nplain\n").expect("write");
        let response = Analyzer::analyze_file(AnalyzeFileArgs {
            path: xyz,
            limit: 0,
            enable_usages: false,
            with_ast: false,
        });
        assert!(!response.is_error, "{:?}", response.error);
        let analysis = response.content.expect("analysis");
        assert!(analysis.ast.is_none());
        assert_eq!(analysis.todos.len(), 1);
    }

    #[test]
    fn test_analyze_dir_facade_with_ast() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("a.rs"), "fn one() {}\n").expect("write");
        let response = Analyzer::analyze_dir(AnalyzeDirArgs {
            path: dir.path().to_path_buf(),
            max_depth: 3,
            respect_agentignore: false,
            with_ast: true,
            enable_usages: false,
        });
        assert!(!response.is_error, "{:?}", response.error);
        let analysis = response.content.expect("analysis");
        assert_eq!(analysis.file_count, 1);
        let leaf = &analysis.structure.children.as_ref().expect("children")[0];
        assert_eq!(leaf.ast.as_ref().expect("ast").functions, 1);
    }
}
