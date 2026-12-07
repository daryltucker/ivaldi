//! Checkbox discovery and line rewriting for toggle_checkbox.

use super::CheckboxMatch;
use crate::markdown::sections::heading_path;
use crate::observe::vecq::span_of;
use serde_json::Value;

/// vecq nests language properties under `attributes` (`task`/`checked`).
fn item_flags(item: &Value) -> (Option<bool>, Option<bool>) {
    let attrs = item.get("attributes");
    let task = attrs.and_then(|a| a.get("task")).and_then(|v| v.as_bool());
    let checked = attrs
        .and_then(|a| a.get("checked"))
        .and_then(|v| v.as_bool());
    (task, checked)
}

fn checkbox_of(content: &str, item: &Value) -> Option<CheckboxMatch> {
    let (task, checked) = item_flags(item);
    if task != Some(true) {
        return None;
    }
    let text = item.get("content")?.as_str()?;
    let line_start = item.get("line_start")?.as_u64()? as usize;
    let span = span_of(item);
    let full_line = span
        .as_ref()
        .map(|s| {
            content[s.start..s.end]
                .lines()
                .next()
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or_else(|| text.lines().next().unwrap_or("").to_string());
    Some(CheckboxMatch {
        line: line_start,
        content: text.to_string(),
        current_state: checked?,
        full_line,
        section: heading_path(item).unwrap_or_default(),
        span,
    })
}

/// Task items whose text contains `pattern` (case-insensitive), optionally
/// only those directly under `section`.
pub(super) fn find_matching_checkboxes(
    content: &str,
    json: &Value,
    pattern: &str,
    section: Option<&[String]>,
) -> Vec<CheckboxMatch> {
    let wanted = pattern.to_lowercase();
    get_all_checkboxes(content, json)
        .into_iter()
        .filter(|cb| cb.content.to_lowercase().contains(&wanted))
        .filter(|cb| section.is_none_or(|s| cb.section == s))
        .collect()
}

/// Every task item in the document, in document order.
pub(super) fn get_all_checkboxes(content: &str, json: &Value) -> Vec<CheckboxMatch> {
    json.get("list_items")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|i| checkbox_of(content, i))
                .collect()
        })
        .unwrap_or_default()
}

/// Find similar checkboxes for suggestions: each carries its section path —
/// the address a retry uses (L-11) — and its line, for humans.
pub(super) fn find_similar_checkboxes(
    pattern: &str,
    checkboxes: &[CheckboxMatch],
) -> Vec<serde_json::Value> {
    let pattern_lower = pattern.to_lowercase();
    let mut similar = Vec::new();

    for checkbox in checkboxes {
        let content_lower = checkbox.content.to_lowercase();
        if content_lower.contains(&pattern_lower)
            || levenshtein_distance(&pattern_lower, &content_lower) <= 3
        {
            similar.push(serde_json::json!({
                "content": checkbox.content,
                "section": checkbox.section,
                "line": checkbox.line,
            }));
            if similar.len() >= 3 {
                break;
            }
        }
    }

    similar
}

/// Generate the new checkbox text: the first `[ ]`/`[x]` marker flips.
pub(super) fn generate_checkbox_line(original: &str, new_state: bool) -> String {
    let checkbox_pattern = if new_state { r"\[ \]" } else { r"\[[xX]\]" };
    let replacement = if new_state { "[x]" } else { "[ ]" };

    regex::Regex::new(checkbox_pattern)
        .expect("static regex is valid")
        .replacen(original, 1, replacement)
        .to_string()
}

/// Calculate Levenshtein distance for fuzzy matching
pub(super) fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let a_len = a_chars.len();
    let b_len = b_chars.len();

    if a_len == 0 {
        return b_len;
    }
    if b_len == 0 {
        return a_len;
    }

    let mut matrix = vec![vec![0usize; b_len + 1]; a_len + 1];

    for (i, row) in matrix.iter_mut().enumerate().take(a_len + 1) {
        row[0] = i;
    }
    for (j, val) in matrix[0].iter_mut().enumerate().take(b_len + 1) {
        *val = j;
    }

    for i in 1..=a_len {
        for j in 1..=b_len {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            matrix[i][j] = (matrix[i - 1][j] + 1)
                .min(matrix[i][j - 1] + 1)
                .min(matrix[i - 1][j - 1] + cost);
        }
    }

    matrix[a_len][b_len]
}
