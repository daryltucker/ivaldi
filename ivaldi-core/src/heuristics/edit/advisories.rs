//! Advisory rendering for the failure-context structures — what the
//! agent actually reads when an edit is refused.

use super::*;
use crate::advisory::AdvisoryMessage;
use serde_json::json;

// ============================================================================
// ADVISORY GENERATION
// ============================================================================

impl NoMatchContext {
    /// Generate an advisory message for a no-match error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let action = if !self.similar_names.is_empty() {
            let suggestion = &self.similar_names[0];
            format!(
                "Did you mean '{}'? (distance: {})",
                suggestion.name, suggestion.distance
            )
        } else if let Some(targets) = &self.available_targets {
            if !targets.functions.is_empty() {
                format!(
                    "Available functions: {}",
                    targets
                        .functions
                        .iter()
                        .take(5)
                        .map(|f| f.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else if !targets.headers.is_empty() {
                format!(
                    "Available headers: {}",
                    targets
                        .headers
                        .iter()
                        .take(5)
                        .map(|h| h.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else {
                "Check available targets in the response".to_string()
            }
        } else {
            "Verify the query syntax and file content".to_string()
        };

        AdvisoryMessage::adt_suggest(
            json!({
                "query": self.query,
                "selector_type": self.selector_type,
                "file": self.file_info,
                "available_targets": self.available_targets,
                "similar_names": self.similar_names,
                "partial_matches": self.partial_matches,
                "context_window": self.context_window,
            }),
            action,
        )
    }
}

impl AmbiguousContext {
    /// Generate an advisory message for an ambiguous match error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let match_summary: Vec<String> = self
            .matches
            .iter()
            .take(5)
            .map(|m| {
                if let Some(parent) = &m.parent {
                    format!("'{}' in {} (line {})", m.name, parent, m.line_start)
                } else {
                    format!("'{}' at line {}", m.name, m.line_start)
                }
            })
            .collect();

        let action = if !self.disambiguation_hints.is_empty() {
            self.disambiguation_hints[0].clone()
        } else {
            format!(
                "Matched {} nodes. Add more specific selector constraints.",
                self.matches.len()
            )
        };

        AdvisoryMessage::adt_suggest(
            json!({
                "query": self.query,
                "selector_type": self.selector_type,
                "file": self.file_info,
                "match_count": self.matches.len(),
                "matches": self.matches,
                "match_summary": match_summary,
                "disambiguation_hints": self.disambiguation_hints,
            }),
            action,
        )
    }
}

impl GrepNoMatchContext {
    /// Generate an advisory message for a grep no match error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let similar_lines: Vec<String> = self
            .similar_lines
            .iter()
            .take(3)
            .map(|line: &String| {
                if line.len() > 60 {
                    format!("{}...", &line[..57])
                } else {
                    line.clone()
                }
            })
            .collect();

        let action = if !self.partial_matches.is_empty() {
            format!(
                "Found {} case-insensitive matches. Try a more specific pattern.",
                self.partial_matches.len()
            )
        } else if !self.similar_lines.is_empty() {
            format!("Similar lines found: {}", similar_lines.join(", "))
        } else {
            "Check your pattern syntax or try a broader search".to_string()
        };

        AdvisoryMessage::adt_suggest(
            json!({
                "pattern": self.pattern,
                "selector_type": SelectorType::Grep,
                "file": self.file_info,
                "partial_matches": self.partial_matches,
                "similar_lines": similar_lines,
                "context_window": self.context_window,
            }),
            action,
        )
    }
}

impl GrepAmbiguousContext {
    /// Generate an advisory message for a grep ambiguous match error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let match_summary: Vec<String> = self
            .matches
            .iter()
            .take(5)
            .map(|m| format!("Line {}: {}", m.line_start, m.name))
            .collect();

        let action = format!(
            "Matched {} lines. Use line numbers or a more specific pattern.",
            self.matches.len()
        );

        AdvisoryMessage::adt_suggest(
            json!({
                "pattern": self.pattern,
                "selector_type": SelectorType::Grep,
                "file": self.file_info,
                "match_count": self.matches.len(),
                "matches": self.matches,
                "match_summary": match_summary,
            }),
            action,
        )
    }
}

impl AnchorNoMatchContext {
    /// Generate an advisory message for an anchor no-match error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let action = match self.closest_line {
            Some(line) if self.whitespace_only => format!(
                "Anchor matches at line {} except for leading whitespace — copy its lines from context_window verbatim.",
                line
            ),
            Some(line) => format!(
                "Anchor text not found verbatim. Closest partial match near line {} — see context_window for the actual text (check whitespace/indentation).",
                line
            ),
            None => {
                "Anchor text not found in the file. Verify against the actual content.".to_string()
            }
        };
        let mut content = json!({
            "anchor_preview": self.anchor_preview,
            "selector_type": SelectorType::Anchor,
            "file": self.file_info,
            "closest_line": self.closest_line,
            "context_window": self.context_window,
        });
        if self.whitespace_only {
            content["whitespace_only"] = json!(true);
        }
        AdvisoryMessage::adt_suggest(content, action)
    }
}

impl AnchorAmbiguousContext {
    /// Generate an advisory message for an anchor ambiguous error
    pub fn to_advisory(&self) -> AdvisoryMessage {
        let action = format!(
            "Anchor matched {} times (lines {}). Extend the anchor with surrounding lines until it is unique.",
            self.match_lines.len(),
            self.match_lines
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
        AdvisoryMessage::adt_suggest(
            json!({
                "anchor_preview": self.anchor_preview,
                "selector_type": SelectorType::Anchor,
                "file": self.file_info,
                "match_lines": self.match_lines,
                "matches": self.matches,
            }),
            action,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_context_window_basic() {
        let content = (1..=20)
            .map(|i| format!("line{}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let window = context_window(&content, 10, 5);
        assert_eq!(window.len(), 11); // ±5 around line 10
        assert!(window[0].contains("    5 | line5"));
        assert!(window[10].contains("   15 | line15"));
    }

    #[test]
    fn test_context_window_clamps_at_edges() {
        let content = "a\nb\nc";
        let window = context_window(content, 1, 5);
        assert_eq!(window.len(), 3);
        assert!(window[0].contains("1 | a"));
        // Center beyond EOF clamps to last line.
        let window = context_window(content, 99, 1);
        assert!(window.iter().any(|l| l.contains("3 | c")));
    }

    #[test]
    fn test_context_window_empty() {
        assert!(context_window("", 1, 5).is_empty());
        assert!(context_window("x", 0, 5).is_empty());
    }
}
