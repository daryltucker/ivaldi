use super::{FileContent, ReadInfo};
use crate::error::IvaldiError;
use crate::observe::vecq::{callee_names, element_label, span_of, span_text, strip_positions};
use crate::{AdvisoryMessage, IvaldiResponse};
use std::path::Path;

/// Read file content using a vecq query (AST-based extraction).
///
/// An element result is returned as its exact source text (its byte span —
/// what `edit_file --query` will replace, so read and write are symmetric).
/// A scalar result is printed as is; any other JSON is pretty-printed with
/// every byte offset removed. Elements that call other symbols get a
/// `calls` advisory so the agent can hop with `trace_symbol`.
///
/// With `section` (Markdown heading path) and no query, the result is the
/// section's text: heading, content and subsections. With both, the query's
/// results are restricted to elements directly under the section.
///
/// Example: `query=".functions[]"` returns all function bodies.
pub fn read_with_query(
    content: &str,
    path: &Path,
    query: Option<&str>,
    section: Option<&[String]>,
) -> IvaldiResponse<FileContent> {
    let file_type = vecq::detect_file_type(&path.to_string_lossy());
    if section.is_some() && file_type != vecq::FileType::Markdown {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
            "`section` addresses Markdown heading paths; {} is {}",
            path.display(),
            file_type
        )));
    }
    let json = match crate::observe::vecq::parse_with_spans_blocking(content, file_type) {
        Ok(j) => j,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Query(format!(
                "vecq could not parse {}: {}",
                path.display(),
                e
            )));
        }
    };
    let scope = match section {
        Some(section) => match crate::markdown::resolve_section(&json, section) {
            Ok(s) => Some(s),
            Err(refusal) => {
                return IvaldiResponse::from_error(IvaldiError::Query(refusal.message()))
                    .with_advisory(AdvisoryMessage::adt_suggest(
                        serde_json::to_value(&refusal).unwrap_or_default(),
                        "Pick one of the section paths present in the file.",
                    ));
            }
        },
        None => None,
    };
    let Some(query) = query else {
        // Section alone: its text, bytes from the heading to the end of its
        // last descendant.
        let scope = scope.expect("section present when query is absent");
        let (Some(start), Some(end)) = (scope.start_byte(), scope.end_byte()) else {
            return IvaldiResponse::from_error(IvaldiError::Internal(
                "vecq returned the section without source spans".into(),
            ));
        };
        let text = &content[start..end];
        return IvaldiResponse::success(FileContent {
            path: path.to_path_buf(),
            content: text.to_string(),
            info: ReadInfo {
                lines_total: content.lines().count(),
                lines_returned: text.lines().count(),
                truncated: false,
                is_binary: false,
            },
        })
        .with_advisory(AdvisoryMessage::tool_info(format!(
            "Section {} ({} elements)",
            scope.path.join(" > "),
            scope.descendants.len()
        )));
    };
    let mut results = match vecq::query_json(&json, query) {
        Ok(r) => r,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Query(format!("vecq query failed: {}", e)))
                .with_advisory(AdvisoryMessage::tool_info("Check query syntax. Examples: '.functions[]', '.imports[]', '.structs[] | select(.name == \"Foo\")'"));
        }
    };
    if let Some(scope) = &scope {
        results.retain(|node| scope.contains_direct(node));
    }
    if results.is_empty() {
        return IvaldiResponse::error("no_matches", format!("Query '{}' matched 0 nodes", query))
            .with_advisory(AdvisoryMessage::tool_info(
                "Try a broader query like '.functions[]' or '.structs[]'",
            ));
    }

    let mut calls: Vec<serde_json::Value> = Vec::new();
    let mut formatted: Vec<String> = Vec::with_capacity(results.len());
    for value in &results {
        if let Some(s) = value.as_str() {
            formatted.push(s.to_string());
            continue;
        }
        if let Some(span) = span_of(value) {
            let Some(text) = span_text(content, &span) else {
                return IvaldiResponse::from_error(IvaldiError::Internal(format!(
                    "span of {} is outside the file",
                    element_label(value)
                )));
            };
            formatted.push(text.to_string());
            let callees = callee_names(value);
            if !callees.is_empty() {
                calls.push(serde_json::json!({
                    "element": element_label(value),
                    "calls": callees,
                }));
            }
            continue;
        }
        let mut scrubbed = value.clone();
        strip_positions(&mut scrubbed);
        formatted
            .push(serde_json::to_string_pretty(&scrubbed).unwrap_or_else(|_| scrubbed.to_string()));
    }

    let output = formatted.join("\n\n---\n\n");
    let lines_returned = output.lines().count();
    let mut response = IvaldiResponse::success(FileContent {
        path: path.to_path_buf(),
        content: output,
        info: ReadInfo {
            lines_total: content.lines().count(),
            lines_returned,
            truncated: false,
            is_binary: false,
        },
    })
    .with_advisory(AdvisoryMessage::tool_info(format!(
        "Query matched {} nodes",
        results.len()
    )));
    if !calls.is_empty() {
        response = response.with_advisory(AdvisoryMessage::tool_info(serde_json::json!({
            "calls": calls,
            "note": "Symbols these elements call. Follow one across files with trace_symbol — no grep needed.",
        })));
    }
    response
}

/// Read file content using a regex pattern (grep-style).
///
/// Returns matching lines with optional context lines before/after.
pub fn read_with_grep(
    content: &str,
    path: &Path,
    pattern: &str,
    context_lines: usize,
) -> IvaldiResponse<FileContent> {
    use crate::error::IvaldiError;
    let regex = match regex::Regex::new(pattern) {
        Ok(r) => r,
        Err(e) => {
            return IvaldiResponse::from_error(IvaldiError::Regex(format!(
                "Invalid regex pattern: {}",
                e
            )));
        }
    };

    let lines: Vec<&str> = content.lines().collect();
    let total_lines = lines.len();

    // Find matching line indices
    let matches: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| regex.is_match(line))
        .map(|(i, _)| i)
        .collect();

    if matches.is_empty() {
        return IvaldiResponse::from_error(IvaldiError::Regex(format!(
            "Pattern '{}' matched 0 lines",
            pattern
        )))
        .with_advisory(AdvisoryMessage::tool_info(
            "Try a broader pattern or check regex syntax",
        ));
    }

    // Build output with context
    let mut output = String::new();
    let mut included: std::collections::HashSet<usize> = std::collections::HashSet::new();

    for &match_idx in &matches {
        let start = match_idx.saturating_sub(context_lines);
        let end = (match_idx + context_lines + 1).min(total_lines);

        // Add separator if we've already added content and there's a gap
        if !output.is_empty() && start > 0 {
            let last_included = included.iter().max().copied().unwrap_or(0);
            if start > last_included + 1 {
                output.push_str("\n...\n\n");
            }
        }

        for (i, item) in lines.iter().enumerate().take(end).skip(start) {
            if !included.contains(&i) {
                included.insert(i);
                let prefix = if i == match_idx { ">>> " } else { "    " };
                output.push_str(&format!("{:4}: {}{}\n", i + 1, prefix, item));
            }
        }
    }

    let lines_returned = included.len();

    IvaldiResponse::success(FileContent {
        path: path.to_path_buf(),
        content: output,
        info: ReadInfo {
            lines_total: total_lines,
            lines_returned,
            truncated: false,
            is_binary: false,
        },
    })
    .with_advisory(AdvisoryMessage::tool_info(format!(
        "Pattern matched {} lines (showing with {} lines context)",
        matches.len(),
        context_lines
    )))
}
