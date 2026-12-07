//! # Observation Module
//!
//! ## PURPOSE
//! Provides safe file reading capabilities ("Telescope").
//!
//! ## PHILOSOPHY
//! - **Focused View**: "Read this specific thing"
//! - **Blast Shields**: Protect Agent from binary dumps, huge files, and memory exhaustion.
//! - **Smart Truncation**: Give context (head/tail) rather than exploding.
//!
//! ## KEY TYPES
//! - `Observer` trait
//! - `ReadOptions` struct

use crate::IvaldiResponse;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Arguments for the read_file tool
///
/// **Behavior**: Reads file content.
/// **Safety**:
/// - **Blast Shield**: 10MB limit.
/// - **Binary Protection**: Fails on binary files.
/// - **Smart Truncation**: If no lines specified and >1000 lines, returns head (500) + tail (500).
///   **Usage**:
///   1. Read without args first.
///   2. If truncated, use `from_line`/`to_line` to read specific sections.
///   3. Use `query` for AST-based extraction (e.g., ".functions[]").
///   4. Use `grep` for regex pattern matching.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(deny_unknown_fields)]
pub struct ReadFileArgs {
    /// Path to the file to read
    pub path: PathBuf,

    /// Start line (1-indexed, inclusive)
    pub from_line: Option<usize>,

    /// End line (1-indexed, inclusive)
    pub to_line: Option<usize>,

    /// Force read even if binary/large (dangerous!)
    #[serde(default = "default_read_force")]
    pub force: bool,

    /// vecq query for AST-based extraction (e.g., ".functions[]", ".imports[]").
    /// An element comes back as its exact bytes — the same span
    /// `edit_file --query` replaces, so read and write are symmetric. Its
    /// doc comment is leading trivia, not part of the element, and is not
    /// included; `grep` or a line range shows it.
    pub query: Option<String>,

    /// Markdown only: a heading path, outermost first (e.g. `["Title", "Tasks"]`).
    /// Alone, returns that section's text (heading, content, subsections);
    /// with `query`, restricts the query to elements directly under it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Vec<String>>,

    /// Regex pattern for line matching (e.g., "^use ", "TODO:")
    pub grep: Option<String>,

    /// Number of context lines around grep matches (default: 2)
    #[serde(default = "default_context_lines")]
    pub context_lines: Option<usize>,

    /// Maximum content bytes to return (default: 0 = no limit)
    /// Cannot exceed IVALDI_MAX_CONTENT if set.
    #[serde(default)]
    pub limit: usize,
}

fn default_read_force() -> bool {
    false
}
fn default_context_lines() -> Option<usize> {
    Some(2)
}

/// Content of a read file
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FileContent {
    pub path: PathBuf,
    pub content: String,
    pub info: ReadInfo,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ReadInfo {
    pub lines_total: usize,
    pub lines_returned: usize,
    pub truncated: bool,
    pub is_binary: bool,
}

/// Arguments for the read_files tool
///
/// **Behavior**: Reads several files in one call, each with `read_file`'s
/// shields (10 MB, binary, head/tail truncation past 1000 lines).
/// **Result**: `results` is an array in the order asked — one entry per
/// path with `path` and that file's own `result`. A file that cannot be
/// read is an error entry (`file_not_found`, `binary_detected`, …) and
/// the others are still returned. Two tiers on purpose: a path outside
/// the root refuses the whole call (`outside_root`), because nothing
/// outside the root is read, while a missing file inside it is reported
/// in its entry so one typo does not cost the batch.
/// **Usage**: a handful of related files at once (a module and its tests,
/// a config and its template). For one file, or a range/element/section
/// of one, use `read_file`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadFilesArgs {
    pub paths: Vec<PathBuf>,
}

/// One requested file: the path as asked and its read result.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FileResult {
    pub path: PathBuf,
    pub result: IvaldiResponse<FileContent>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FilesContent {
    /// One entry per requested path, in the order requested. A map keyed
    /// by path lost the order the agent asked in.
    pub results: Vec<FileResult>,
}

pub trait Observer {
    fn read_file(args: ReadFileArgs) -> IvaldiResponse<FileContent>;

    // Default implementation can loop, but specific impls might optimize
    fn read_files(args: ReadFilesArgs) -> IvaldiResponse<FilesContent> {
        let mut results = Vec::with_capacity(args.paths.len());
        for path in args.paths {
            let read_args = ReadFileArgs {
                path: path.clone(),
                from_line: None,
                to_line: None,
                force: false,
                query: None,
                section: None,
                grep: None,
                context_lines: None,
                limit: 0,
            };
            let result = Self::read_file(read_args);
            results.push(FileResult { path, result });
        }
        IvaldiResponse::success(FilesContent { results })
    }
}

pub struct FsObserver;

mod read;
// SELECTOR HELPER FUNCTIONS
// ============================================================================

mod selectors;

pub mod analyze;
pub mod git;
pub mod search;
pub mod slice;
pub mod syslogs;
pub mod text_search;
pub mod trace;
pub mod vecq;

pub use analyze::{AnalyzeDirArgs, AnalyzeFileArgs, Analyzer};
pub use git::*;
pub use search::{SearchCodeArgs, search_code};
pub use slice::{SliceCodebaseArgs, slice_codebase};
pub use syslogs::*;
pub use text_search::{SearchTextArgs, search_text};
pub use trace::{TraceSymbolArgs, trace_symbol};
