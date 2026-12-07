//! # search_text — grep that honours `.agentignore`
//!
//! ## PURPOSE
//! "Where does this string appear?" without `run_command grep -rn`, which
//! walks `target/`, vendored trees and lockfiles and dumps them on the agent.
//! One walk (the same contract as the lenses and `trace_symbol`:
//! `.agentignore` respected by default, hidden skipped, 10 MB shield), binary
//! files skipped, every match reported with its line and a numbered context
//! window, grouped by file, capped.
//!
//! ## KEY TYPES
//! - `SearchTextArgs` — `{ path, pattern, context_lines, depth, … }`
//! - `TextHits` — `{ files: [{file, matches: [{line, text, context}]}], … }`

use crate::observe::slice::collect::{MAX_FILE_BYTES_PUBLIC, walk};
use crate::{AdvisoryMessage, IvaldiResponse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Arguments for the search_text tool
///
/// **Behavior**: Regex search over the text of every file under `path`
/// (or one file), grouped by file, each match with its 1-indexed line and a
/// numbered context window. Walks like the other directory tools:
/// `.agentignore` respected by default, hidden entries skipped, files over
/// 10 MB and binary files skipped and counted — so a search never dumps
/// build output, vendored code or lockfiles on you.
///
/// **Usage**: Use instead of `run_command grep`. For symbols prefer
/// `trace_symbol` (calls/imports) or `search_code` (elements); use this for
/// literal strings, error messages, config keys, comments.
///
/// **Example**: `{ "path": "src", "pattern": "TODO\\(", "context_lines": 1 }`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchTextArgs {
    /// File or directory to search (default: ".")
    #[serde(default = "default_root")]
    pub path: PathBuf,
    /// Regex (Rust syntax); matched per line. Escape literal metacharacters.
    pub pattern: String,
    /// Case-insensitive match (default: false)
    #[serde(default)]
    pub ignore_case: bool,
    /// Lines of context around each match (default: 2)
    #[serde(default = "default_context")]
    pub context_lines: usize,
    /// Maximum walk depth (default: 5)
    #[serde(default = "default_depth")]
    pub depth: usize,
    /// Optional glob to restrict files by name (e.g. "*.rs")
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glob: Option<String>,
    /// Whether to respect .agentignore (default: true). A signal-to-noise
    /// filter, not a security boundary.
    #[serde(default = "default_true")]
    pub respect_agentignore: bool,
    /// Maximum matches to return (default: 0 = no limit; capped by IVALDI_MAX_CONTENT)
    #[serde(default)]
    pub limit: usize,
    /// Skip N matches (pagination)
    #[serde(default)]
    pub offset: usize,
}

fn default_root() -> PathBuf {
    PathBuf::from(".")
}
fn default_context() -> usize {
    2
}
fn default_depth() -> usize {
    5
}
fn default_true() -> bool {
    true
}

/// One matching line.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextMatch {
    /// 1-indexed line of the match
    pub line: usize,
    /// The matching line, as written
    pub text: String,
    /// Numbered lines around the match (`"  12 | …"`, the match marked `>`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub context: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileHits {
    pub file: String,
    pub matches: Vec<TextMatch>,
}

/// The result of search_text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextHits {
    pub pattern: String,
    pub files: Vec<FileHits>,
    pub files_scanned: usize,
    /// Files skipped as binary or over the size shield (never silently)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<String>,
}

impl TextHits {
    pub fn match_count(&self) -> usize {
        self.files.iter().map(|f| f.matches.len()).sum()
    }
}

/// Effective cap: min(agent limit, IVALDI_MAX_CONTENT); 0 = none.
fn effective_limit(limit: usize) -> usize {
    match std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        Some(max) if limit > 0 => limit.min(max),
        Some(max) => max,
        None => limit,
    }
}

fn rel(root: &Path, path: &Path) -> String {
    let base = if root.is_file() {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

/// A file is binary when its first KiB carries a NUL (the read_file rule).
fn is_binary(bytes: &[u8]) -> bool {
    bytes.iter().take(1024).any(|&b| b == 0)
}

fn context_window(lines: &[&str], hit: usize, radius: usize) -> Vec<String> {
    if radius == 0 {
        return Vec::new();
    }
    let start = hit.saturating_sub(radius);
    let end = (hit + radius).min(lines.len() - 1);
    (start..=end)
        .map(|i| {
            let mark = if i == hit { '>' } else { ' ' };
            format!("{mark}{:>5} | {}", i + 1, lines[i])
        })
        .collect()
}

pub async fn search_text(args: SearchTextArgs) -> IvaldiResponse<TextHits> {
    use crate::error::IvaldiError;
    if !args.path.exists() {
        return IvaldiResponse::from_error(IvaldiError::FileNotFound(args.path));
    }
    let mut builder = regex::RegexBuilder::new(&args.pattern);
    builder.case_insensitive(args.ignore_case);
    let regex = match builder.build() {
        Ok(r) => r,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Regex(format!(
                "Invalid regex pattern: {}",
                e
            )));
        }
    };
    let glob = match args.glob.as_deref().map(glob::Pattern::new) {
        None => None,
        Some(Ok(g)) => Some(g),
        Some(Err(e)) => {
            return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
                "Invalid glob: {}",
                e
            )));
        }
    };

    let (targets, _) = walk(&args.path, args.depth, args.respect_agentignore);
    let walked: Vec<std::path::PathBuf> = targets.iter().map(|(p, _, _)| p.clone()).collect();
    let mut hits = TextHits {
        pattern: args.pattern.clone(),
        files: Vec::new(),
        files_scanned: 0,
        skipped: Vec::new(),
    };
    for (path, size, _) in targets {
        if let Some(g) = &glob
            && !path
                .file_name()
                .map(|n| g.matches_path(Path::new(n)))
                .unwrap_or(false)
        {
            continue;
        }
        let file = rel(&args.path, &path);
        if size > MAX_FILE_BYTES_PUBLIC {
            hits.skipped.push(format!("{file} (file_too_large)"));
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            hits.skipped.push(format!("{file} (read_error)"));
            continue;
        };
        if is_binary(&bytes) {
            hits.skipped.push(format!("{file} (binary)"));
            continue;
        }
        hits.files_scanned += 1;
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let matches: Vec<TextMatch> = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| regex.is_match(l))
            .map(|(i, l)| TextMatch {
                line: i + 1,
                text: l.to_string(),
                context: context_window(&lines, i, args.context_lines),
            })
            .collect();
        if !matches.is_empty() {
            hits.files.push(FileHits { file, matches });
        }
    }

    let total = hits.match_count();
    let cap = effective_limit(args.limit);
    let truncated = paginate(&mut hits, args.offset, cap);

    let mut advisories = vec![AdvisoryMessage::tool_info(format!(
        "Scanned {} files, {} matches in {} files",
        hits.files_scanned,
        total,
        hits.files.len()
    ))];
    if truncated {
        advisories.push(AdvisoryMessage::tool_warn(format!(
            "Matches truncated to {} (limit or IVALDI_MAX_CONTENT); use `offset` to page.",
            cap
        )));
    }
    if !hits.skipped.is_empty() {
        advisories.push(AdvisoryMessage::tool_info(format!(
            "{} file(s) skipped (binary or over 10 MB) — listed in `skipped`.",
            hits.skipped.len()
        )));
    }
    advisories.extend(crate::util::agentignore::walk_advisories(
        &args.path,
        args.respect_agentignore,
        &walked,
        total,
    ));
    IvaldiResponse::success_with_advisory(hits, advisories)
}

/// Page the flat match list; returns whether anything was cut.
fn paginate(hits: &mut TextHits, offset: usize, cap: usize) -> bool {
    let mut skip = offset;
    let mut keep = if cap == 0 { usize::MAX } else { cap };
    let mut truncated = false;
    for file in &mut hits.files {
        let mut kept = Vec::new();
        for m in file.matches.drain(..) {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if keep == 0 {
                truncated = true;
                continue;
            }
            keep -= 1;
            kept.push(m);
        }
        file.matches = kept;
    }
    hits.files.retain(|f| !f.matches.is_empty());
    truncated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_marks_the_hit_and_clamps_at_edges() {
        let lines = ["a", "b", "c"];
        assert_eq!(
            context_window(&lines, 0, 1),
            vec![">    1 | a".to_string(), "     2 | b".to_string()]
        );
        assert!(context_window(&lines, 1, 0).is_empty());
    }

    #[test]
    fn binary_detection_is_the_nul_rule() {
        assert!(is_binary(b"abc\0def"));
        assert!(!is_binary(b"plain text\n"));
    }
}
