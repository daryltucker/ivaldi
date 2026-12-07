//! Literal anchor selector — exact text match, uniqueness enforced: zero
//! matches or two-plus matches refuse the edit with rich context:
//! `assert old in s; s.replace(old, new, 1)`.
//!
//! Parser-independent — either the text is present or it is not — and safe
//! because uniqueness is enforced: zero matches or two-plus matches refuse
//! the edit with rich context. Matching is EXACT, including whitespace; the
//! ±5-line failure context makes a whitespace mismatch cheap to correct in
//! the same turn.

use anyhow::anyhow;

use super::{ResolvedEdit, RichEditError};
use crate::heuristics::edit::{
    AMBIGUOUS_CONTEXT_MATCHES, AMBIGUOUS_CONTEXT_RADIUS, AnchorAmbiguousContext,
    AnchorNoMatchContext, CONTEXT_RADIUS, FileInfo, MatchInfo, context_window,
};

/// Resolve a literal anchor against the buffer. Exactly one occurrence
/// required; the replacement is spliced verbatim (no Smart Surgery
/// heuristics — the agent supplied literal text on both sides).
pub fn resolve_anchor(
    content: &str,
    anchor: &str,
    replacement: &str,
) -> Result<ResolvedEdit, RichEditError> {
    if anchor.is_empty() {
        return Err(RichEditError::Anyhow(anyhow!(
            "Anchor must be a non-empty literal string"
        )));
    }

    let occurrences: Vec<usize> = match_indices(content, anchor);

    match occurrences.len() {
        0 => Err(RichEditError::AnchorNoMatch(Box::new(no_match_context(
            content, anchor,
        )))),
        1 => {
            let start = occurrences[0];
            let end = start + anchor.len();
            Ok(ResolvedEdit {
                indent_mismatch: None,
                start_byte: start,
                end_byte: end,
                replacement_text: replacement.to_string(),
                heuristics_triggered: Vec::new(),
                start_line: line_of(content, start),
                end_line: line_of(content, end.saturating_sub(1).max(start)),
                column_start: 1,
                site: None,
                selector_kind: "anchor",
            })
        }
        _ => Err(RichEditError::AnchorAmbiguous(Box::new(ambiguous_context(
            content,
            anchor,
            &occurrences,
        )))),
    }
}

fn match_indices(content: &str, anchor: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(pos) = content[from..].find(anchor) {
        let at = from + pos;
        found.push(at);
        // Advance one byte, not one anchor length: overlapping occurrences
        // still count toward ambiguity (they are distinct edit sites).
        from = at + 1;
        if found.len() > 32 {
            break; // enough to prove ambiguity; don't scan a pathological file forever
        }
    }
    found
}

/// 1-indexed line containing byte offset `at`.
fn line_of(content: &str, at: usize) -> usize {
    content[..at.min(content.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

fn file_info(content: &str) -> FileInfo {
    FileInfo {
        path: "unknown".to_string(), // Will be set by the calling function
        file_type: "text".to_string(),
        total_lines: content.lines().count(),
        total_bytes: content.len(),
    }
}

fn anchor_preview(anchor: &str) -> String {
    let first = anchor.lines().next().unwrap_or("");
    let mut preview: String = first.chars().take(80).collect();
    if anchor.lines().count() > 1 || first.chars().count() > 80 {
        preview.push_str(" ...");
    }
    preview
}

fn no_match_context(content: &str, anchor: &str) -> AnchorNoMatchContext {
    // An indentation-only miss is the common case (d9): say so, and point at
    // the one place it would have matched.
    let indent_miss = indentation_only_match(content, anchor);
    // Otherwise the best-candidate hunt: the first line of the anchor,
    // trimmed, is the most identifying piece the agent gave us. Find where it
    // (or its trimmed form) appears and show the real text there.
    let needle = anchor.lines().next().unwrap_or(anchor).trim();
    let closest_line = if indent_miss.is_some() {
        indent_miss
    } else if needle.is_empty() {
        None
    } else {
        content
            .lines()
            .position(|line| line.contains(needle) || line.trim() == needle)
            .map(|i| i + 1)
            .or_else(|| fuzzy_closest_line(content, needle))
    };

    AnchorNoMatchContext {
        anchor_preview: anchor_preview(anchor),
        file_info: file_info(content),
        context_window: closest_line
            .map(|line| context_window(content, line, CONTEXT_RADIUS))
            .unwrap_or_default(),
        closest_line,
        whitespace_only: indent_miss.is_some(),
    }
}

/// The 1-indexed line where `anchor` matches if leading whitespace on every
/// line is ignored — and only if it matches there exactly once. The first
/// anchor line may start mid-line (an anchor is a substring), so it is
/// compared as a suffix; the rest as whole trimmed lines, the last as a prefix.
fn indentation_only_match(content: &str, anchor: &str) -> Option<usize> {
    let want: Vec<&str> = anchor.lines().map(str::trim_start).collect();
    if want.len() < 2 {
        return None; // a one-line anchor is indentation-insensitive already
    }
    let have: Vec<&str> = content.lines().map(str::trim_start).collect();
    let last = want.len() - 1;
    let mut found = None;
    for start in 0..have.len().saturating_sub(last) {
        let fits = want.iter().enumerate().all(|(i, w)| {
            let h = have[start + i];
            match i {
                0 => h.ends_with(w),
                i if i == last => h.starts_with(w),
                _ => h == *w,
            }
        });
        if fits {
            if found.is_some() {
                return None; // ambiguous even without whitespace: no claim
            }
            found = Some(start + 1);
        }
    }
    found
}

/// Closest line by edit distance to the needle, if plausibly related.
fn fuzzy_closest_line(content: &str, needle: &str) -> Option<usize> {
    let threshold = (needle.chars().count() / 4).max(3);
    content
        .lines()
        .enumerate()
        .map(|(i, line)| {
            (
                i + 1,
                crate::heuristics::edit::levenshtein_distance(needle, line.trim()),
            )
        })
        .min_by_key(|&(_, d)| d)
        .filter(|&(_, d)| d <= threshold)
        .map(|(line, _)| line)
}

fn ambiguous_context(content: &str, anchor: &str, occurrences: &[usize]) -> AnchorAmbiguousContext {
    let match_lines: Vec<usize> = occurrences.iter().map(|&at| line_of(content, at)).collect();
    let matches: Vec<MatchInfo> = match_lines
        .iter()
        .take(AMBIGUOUS_CONTEXT_MATCHES)
        .map(|&line| MatchInfo {
            name: anchor_preview(anchor),
            line_start: line,
            line_end: line,
            signature: None,
            parent: None,
            content_preview: None,
            context: context_window(content, line, AMBIGUOUS_CONTEXT_RADIUS),
        })
        .collect();

    AnchorAmbiguousContext {
        anchor_preview: anchor_preview(anchor),
        file_info: file_info(content),
        match_lines,
        matches,
    }
}
