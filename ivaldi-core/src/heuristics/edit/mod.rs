//! # Edit Operation Heuristics
//!
//! ## PURPOSE
//! Provide rich "Crime Scene" context when edit operations fail.
//! This eliminates the need for agents to make additional round trips
//! to investigate why their edit didn't work.
//!
//! ## HEURISTICS
//! - `EditNoMatch`: Query returned 0 results - show what IS available
//! - `EditAmbiguous`: Query returned >1 results - show all matches
//! - `EditGrepNoMatch`: Grep pattern found nothing - show similar lines
//! - `EditGrepAmbiguous`: Grep matched multiple - show all matching lines
//! - `AnchorNoMatch` / `AnchorAmbiguous`: literal anchor failures
//! - Every refusal carries a `context_window`: the actual lines around the
//!   best candidate, numbered, so the agent's next edit lands without a
//!   re-read round trip.

mod advisories;
pub mod similarity;
pub use similarity::{
    extract_target_name_from_query, find_similar_names, generate_disambiguation_hints,
    levenshtein_distance,
};

use serde::{Deserialize, Serialize};

/// Radius (lines) of the context window around a refusal's best candidate.
pub const CONTEXT_RADIUS: usize = 5;
/// Radius (lines) around each match in an ambiguous refusal.
pub const AMBIGUOUS_CONTEXT_RADIUS: usize = 2;
/// How many ambiguous matches get a context window (the rest are counted).
pub const AMBIGUOUS_CONTEXT_MATCHES: usize = 5;

/// Build a numbered context window around `center_line` (1-indexed).
/// Honours IVALDI_MAX_CONTENT as a byte cap on the whole window.
pub fn context_window(content: &str, center_line: usize, radius: usize) -> Vec<String> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() || center_line == 0 {
        return Vec::new();
    }
    let center = center_line.min(lines.len());
    let start = center.saturating_sub(radius).max(1);
    let end = (center + radius).min(lines.len());
    let byte_cap = std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(usize::MAX);

    let mut window = Vec::new();
    let mut bytes = 0usize;
    for n in start..=end {
        let rendered = format!("{:>5} | {}", n, lines[n - 1]);
        bytes += rendered.len();
        if bytes > byte_cap {
            window.push("... [context truncated: IVALDI_MAX_CONTENT]".to_string());
            break;
        }
        window.push(rendered);
    }
    window
}

/// Detailed context for a "no match" edit failure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoMatchContext {
    /// The query/pattern that was attempted
    pub query: String,
    /// Type of selector used
    pub selector_type: SelectorType,
    /// File information
    pub file_info: FileInfo,
    /// Available targets (for AST queries)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_targets: Option<AvailableTargets>,
    /// Similar names (Levenshtein suggestions)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub similar_names: Vec<SimilarName>,
    /// For grep: lines that partially matched
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub partial_matches: Vec<PartialMatch>,
    /// Numbered source lines around the best candidate location
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_window: Vec<String>,
}

/// Detailed context for an "ambiguous match" edit failure.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbiguousContext {
    /// The query/pattern that matched multiple
    pub query: String,
    /// Type of selector used
    pub selector_type: SelectorType,
    /// File information
    pub file_info: FileInfo,
    /// All the matches found
    pub matches: Vec<MatchInfo>,
    /// Hints for disambiguation
    pub disambiguation_hints: Vec<String>,
}

/// Type of selector used in edit
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SelectorType {
    AstQuery,
    Grep,
    LineRange,
    Anchor,
}

/// Basic file information
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileInfo {
    pub path: String,
    pub file_type: String,
    pub total_lines: usize,
    pub total_bytes: usize,
}

/// Available targets in a file (for AST queries)
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AvailableTargets {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub functions: Vec<TargetInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub structs: Vec<TargetInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub classes: Vec<TargetInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<String>,
    /// Variables, constants, statics, TOML/YAML entries, JSON pairs
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variables: Vec<TargetInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<TargetInfo>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub list_items: Vec<ListItemInfo>,
}

/// Info about a single target (function, struct, etc.)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TargetInfo {
    pub name: String,
    pub line_start: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// Info about a list item (for Markdown)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListItemInfo {
    pub content: String,
    pub line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checked: Option<bool>,
}

/// Context for grep pattern no match
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepNoMatchContext {
    pub pattern: String,
    pub file_info: FileInfo,
    pub partial_matches: Vec<PartialMatch>,
    pub similar_lines: Vec<String>,
    /// Numbered source lines around the best candidate location
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_window: Vec<String>,
}

/// Context for grep pattern ambiguous match
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrepAmbiguousContext {
    pub pattern: String,
    pub file_info: FileInfo,
    pub matches: Vec<MatchInfo>,
}

/// Context for a literal anchor that matched nothing: exact text match,
/// uniqueness enforced.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorNoMatchContext {
    /// First line of the anchor, for the summary
    pub anchor_preview: String,
    pub file_info: FileInfo,
    /// Numbered source lines around the closest partial match
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context_window: Vec<String>,
    /// 1-indexed line of the closest partial match, if any
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closest_line: Option<usize>,
    /// The anchor occurs exactly once if leading whitespace is ignored: the
    /// miss is indentation only, and `closest_line` is where it starts.
    /// Matching itself stays exact (d9); this only says why it missed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub whitespace_only: bool,
}

/// Context for a literal anchor that matched more than once
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnchorAmbiguousContext {
    pub anchor_preview: String,
    pub file_info: FileInfo,
    /// 1-indexed start line of every match
    pub match_lines: Vec<usize>,
    /// Context windows around the first few matches
    pub matches: Vec<MatchInfo>,
}

/// A similar name suggestion
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimilarName {
    pub name: String,
    pub distance: usize,
    pub category: String,
}

/// A partial match for grep patterns
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartialMatch {
    pub line: usize,
    pub content: String,
    pub match_type: String, // "substring", "case_insensitive", etc.
}

/// Info about a match in ambiguous results
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MatchInfo {
    pub name: String,
    pub line_start: usize,
    pub line_end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_preview: Option<String>,
    /// Numbered source lines around this match (first few matches only)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
}
