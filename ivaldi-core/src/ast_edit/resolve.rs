//! Line-range resolution: validation, the Smart Surgery heuristics
//! (indentation healing, anchor-overlap trimming), and construction of the
//! byte splice that `apply_edits` executes.

use super::span::newline_style;
use super::{ResolvedEdit, RichEditError};

/// Byte offset where each 1-indexed line starts, plus the content length.
fn line_starts(content: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, b) in content.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

/// End byte (exclusive, excluding the newline) of a 1-indexed line.
fn line_end_byte(content: &str, starts: &[usize], line: usize) -> usize {
    if line < starts.len() {
        // Next line starts after this line's newline
        let next = starts[line];
        if next > 0 && content.as_bytes().get(next - 1) == Some(&b'\n') {
            let mut end = next - 1;
            if end > 0 && content.as_bytes().get(end - 1) == Some(&b'\r') {
                end -= 1;
            }
            return end;
        }
        next
    } else {
        content.len()
    }
}

/// Resolve a line-range edit: validate, run the Smart Surgery heuristics,
/// and produce the byte splice. `is_explicit_range` disables anchor trimming
/// (the agent said exactly which lines to replace).
pub(crate) fn resolve_lines(
    content: &str,
    start: usize, // 1-indexed
    end: usize,   // 1-indexed
    replacement: &str,
    is_explicit_range: bool,
) -> Result<ResolvedEdit, RichEditError> {
    let lines: Vec<&str> = content.lines().collect();
    if start < 1 || start > lines.len() + 1 || end < start.saturating_sub(1) || end > lines.len() {
        return Err(RichEditError::InvalidLineRange(format!(
            "Invalid line range: {}-{} (total lines: {})",
            start,
            end,
            lines.len()
        )));
    }

    // --- HEURISTIC 1: Indentation Balancing (The Scalpel's Steady Hand) ---
    // Detect "Base Whitespace" holistically from the target range.
    let target_base_ws = if start <= lines.len() {
        // Sample lines in the range to find the intended base indentation level
        let mut target_ws = "";
        for line in lines.iter().take(end.min(lines.len())).skip(start - 1) {
            if !line.trim().is_empty() {
                let ws_count = line.chars().take_while(|c| c.is_whitespace()).count();
                target_ws = &line[..ws_count];
                break;
            }
        }
        // Fallback to the line before if range is empty/whitespace
        if target_ws.is_empty() && start > 1 {
            let ws_count = lines[start - 2]
                .chars()
                .take_while(|c| c.is_whitespace())
                .count();
            target_ws = &lines[start - 2][..ws_count];
        }
        target_ws
    } else {
        ""
    };

    let mut replacement_lines: Vec<String> = replacement.lines().map(|s| s.to_string()).collect();
    let mut heuristics_triggered = Vec::new();

    if !target_base_ws.is_empty() && !replacement_lines.is_empty() {
        // Find indentation of the first non-empty line of the replacement block
        let replacement_first_ws = replacement_lines
            .iter()
            .find(|l| !l.trim().is_empty())
            .map(|l| l.chars().take_while(|c| c.is_whitespace()).count())
            .unwrap_or(0);

        let target_ws_count = target_base_ws.chars().count();

        // CASE A: Replacement is "naked" (starts at col 0) — heal by adding target indentation.
        // We allow up to 100 lines for this surgery to handle typical logic blocks.
        if replacement_first_ws == 0 && replacement_lines.len() < 100 && target_ws_count > 0 {
            for line in &mut replacement_lines {
                if !line.is_empty() {
                    *line = format!("{}{}", target_base_ws, line);
                }
            }
            heuristics_triggered.push("indentation_healing".to_string());

        // CASE B: Replacement already has indentation that differs from target — return error.
        } else if replacement_first_ws > 0 && replacement_first_ws != target_ws_count {
            // Mode C: R≠0 AND R≠T → Hard error, no apply
            return Err(RichEditError::IndentationMismatch(
                replacement_first_ws,
                target_ws_count,
            ));
        }
    }

    // --- HEURISTIC 2: Anchor Overlap Trimming ---
    // Prevent duplicated lines if the Agent included surrounding context anchors.
    // Compare TRIMMED content to handle whitespace differences between
    // agent replacement and file content.
    // Skipped when an explicit line range was provided.
    if !is_explicit_range {
        // Trim leading overlaps (compared to line immediately BEFORE start)
        if start > 1 && !replacement_lines.is_empty() {
            let before_trimmed = lines[start - 2].trim();
            if replacement_lines[0].trim() == before_trimmed {
                replacement_lines.remove(0);
                heuristics_triggered.push("anchor_trimming_leading".to_string());
            }
        }
        // Trim trailing overlaps (compared to line immediately AFTER end)
        if end < lines.len() && !replacement_lines.is_empty() {
            let after_trimmed = lines[end].trim();
            if replacement_lines
                .last()
                .is_some_and(|l| l.trim() == after_trimmed)
            {
                replacement_lines.pop();
                heuristics_triggered.push("anchor_trimming_trailing".to_string());
            }
        }
    }

    // --- Byte splice construction ---
    // Replacement text adopts the file's newline style: bytes outside the
    // span are never touched, and bytes inside match their surroundings.
    let starts = line_starts(content);
    let nl = newline_style(content);
    let bytes = content.as_bytes();
    let (start_byte, end_byte, replacement_text) = if end >= start {
        // Replace lines start..=end
        let span_start = starts[start - 1];
        let span_end = line_end_byte(content, &starts, end);
        if replacement_lines.is_empty() {
            // Deleting the lines entirely: consume one adjacent line ending
            // so no empty line is left behind.
            if bytes[span_end..].starts_with(b"\r\n") {
                (span_start, span_end + 2, String::new())
            } else if bytes.get(span_end) == Some(&b'\n') {
                (span_start, span_end + 1, String::new())
            } else if span_start >= 2 && &bytes[span_start - 2..span_start] == b"\r\n" {
                (span_start - 2, span_end, String::new())
            } else if span_start >= 1 && bytes[span_start - 1] == b'\n' {
                (span_start - 1, span_end, String::new())
            } else {
                (span_start, span_end, String::new())
            }
        } else {
            (span_start, span_end, replacement_lines.join(nl))
        }
    } else {
        // Insertion before line `start` (end == start - 1)
        let text = replacement_lines.join(nl);
        if start <= lines.len() {
            let at = starts[start - 1];
            (at, at, format!("{}{}", text, nl))
        } else {
            // Insertion at EOF
            let at = content.len();
            if content.is_empty() {
                (at, at, text)
            } else if content.ends_with('\n') {
                (at, at, format!("{}{}", text, nl))
            } else {
                (at, at, format!("{}{}", nl, text))
            }
        }
    };

    Ok(ResolvedEdit {
        indent_mismatch: None,
        start_byte,
        end_byte,
        replacement_text,
        heuristics_triggered,
        start_line: start,
        end_line: end,
        column_start: 1,
        site: None,
        selector_kind: "lines",
    })
}
