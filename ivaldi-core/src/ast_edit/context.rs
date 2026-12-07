//! Crime Scene context builders: when an edit is refused, assemble what the
//! agent needs to correct itself in the same turn — including the ±N-line
//! context window around the best candidate — the ±N lines numbered so the
//! agent's next edit lands without a re-read round trip.

use anyhow::Result;
use serde_json::Value;
use vecq::FileType;

use targets::{build_available_targets, find_candidates_for_file_type};

mod targets;

use crate::heuristics::edit::{
    AMBIGUOUS_CONTEXT_MATCHES, AMBIGUOUS_CONTEXT_RADIUS, AmbiguousContext, AvailableTargets,
    CONTEXT_RADIUS, FileInfo, GrepAmbiguousContext, GrepNoMatchContext, MatchInfo, NoMatchContext,
    PartialMatch, SelectorType, context_window, extract_target_name_from_query, find_similar_names,
    generate_disambiguation_hints, levenshtein_distance,
};

fn file_info(file_type: &str, content: &str) -> FileInfo {
    FileInfo {
        path: "unknown".to_string(), // Will be set by the calling function
        file_type: file_type.to_string(),
        total_lines: content.lines().count(),
        total_bytes: content.len(),
    }
}

/// Build context for no match errors
pub(super) async fn build_no_match_context(
    query: &str,
    file_type: FileType,
    content: &str,
    json: &Value,
) -> Result<NoMatchContext> {
    // Extract target name from query for similarity matching
    let target_name = extract_target_name_from_query(query);

    // Build available targets based on file type
    let available_targets = build_available_targets(file_type, json).await?;

    // Find similar names
    let similar_names = if let Some(target) = &target_name {
        let candidates = find_candidates_for_file_type(file_type, json).await?;
        let candidate_refs: Vec<(&str, &str)> = candidates
            .iter()
            .map(|(name, cat)| (name.as_str(), cat.as_str()))
            .collect();
        find_similar_names(target, &candidate_refs, 5)
    } else {
        Vec::new()
    };

    // Context window around the best candidate: the closest similar name's
    // location if we have one, else the first available target.
    let best_line = similar_names
        .first()
        .and_then(|s| target_line_by_name(&available_targets, &s.name))
        .or_else(|| first_target_line(&available_targets));
    let window = best_line
        .map(|line| context_window(content, line, CONTEXT_RADIUS))
        .unwrap_or_default();

    Ok(NoMatchContext {
        query: query.to_string(),
        selector_type: SelectorType::AstQuery,
        file_info: file_info(&file_type.to_string(), content),
        available_targets: Some(available_targets),
        similar_names,
        partial_matches: Vec::new(),
        context_window: window,
    })
}

fn target_line_by_name(targets: &AvailableTargets, name: &str) -> Option<usize> {
    targets
        .functions
        .iter()
        .chain(&targets.structs)
        .chain(&targets.classes)
        .chain(&targets.variables)
        .chain(&targets.headers)
        .find(|t| t.name == name)
        .map(|t| t.line_start)
        .or_else(|| {
            targets
                .list_items
                .iter()
                .find(|i| i.content == name)
                .map(|i| i.line)
        })
}

fn first_target_line(targets: &AvailableTargets) -> Option<usize> {
    targets
        .functions
        .first()
        .or_else(|| targets.structs.first())
        .or_else(|| targets.classes.first())
        .or_else(|| targets.variables.first())
        .or_else(|| targets.headers.first())
        .map(|t| t.line_start)
}

/// Build context for ambiguous match errors
pub(super) async fn build_ambiguous_context(
    query: &str,
    file_type: FileType,
    content: &str,
    results: &[Value],
) -> Result<AmbiguousContext> {
    // Convert results to match info; first few carry a ±2-line window
    let matches: Vec<MatchInfo> = results
        .iter()
        .enumerate()
        .map(|(i, node)| {
            let name = node
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown")
                .to_string();
            let line_start = node.get("line_start").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            let line_end = node.get("line_end").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            // vecq puts the signature under `attributes`; the parent is the
            // crumbtrail (`impl S`). Top-level `signature`/`parent` never existed.
            let signature = node
                .pointer("/attributes/signature")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let parent = node
                .get("crumbtrail")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let content_preview = node.get("content").and_then(|v| v.as_str()).map(|s| {
                let mut s = s.to_string();
                if s.len() > 50 {
                    s.truncate(47);
                    s.push_str("...");
                }
                s
            });
            let context = if i < AMBIGUOUS_CONTEXT_MATCHES {
                context_window(content, line_start, AMBIGUOUS_CONTEXT_RADIUS)
            } else {
                Vec::new()
            };

            MatchInfo {
                name,
                line_start,
                line_end,
                signature,
                parent,
                content_preview,
                context,
            }
        })
        .collect();

    let disambiguation_hints = generate_disambiguation_hints(&matches, query);

    Ok(AmbiguousContext {
        query: query.to_string(),
        selector_type: SelectorType::AstQuery,
        file_info: file_info(&file_type.to_string(), content),
        matches,
        disambiguation_hints,
    })
}

pub(super) fn build_grep_no_match_context(
    pattern: &str,
    content: &str,
    partial_matches: Vec<PartialMatch>,
) -> GrepNoMatchContext {
    let (similar_lines, similar_line_no) = find_similar_lines(pattern, content);
    let best_line = partial_matches.first().map(|p| p.line).or(similar_line_no);
    let window = best_line
        .map(|line| context_window(content, line, CONTEXT_RADIUS))
        .unwrap_or_default();

    GrepNoMatchContext {
        pattern: pattern.to_string(),
        file_info: file_info("text", content),
        partial_matches,
        similar_lines,
        context_window: window,
    }
}

pub(super) fn build_grep_ambiguous_context(
    pattern: &str,
    content: &str,
    matches: Vec<(usize, String)>,
) -> GrepAmbiguousContext {
    let match_infos: Vec<MatchInfo> = matches
        .into_iter()
        .enumerate()
        .map(|(i, (line, text))| MatchInfo {
            name: text.clone(),
            line_start: line,
            line_end: line,
            signature: None,
            parent: None,
            content_preview: Some(text),
            context: if i < AMBIGUOUS_CONTEXT_MATCHES {
                context_window(content, line, AMBIGUOUS_CONTEXT_RADIUS)
            } else {
                Vec::new()
            },
        })
        .collect();

    GrepAmbiguousContext {
        pattern: pattern.to_string(),
        file_info: file_info("text", content),
        matches: match_infos,
    }
}

/// Find lines that might be similar to the pattern.
/// Returns (similar line texts, 1-indexed line of the first similar line).
fn find_similar_lines(pattern: &str, content: &str) -> (Vec<String>, Option<usize>) {
    let mut similar = Vec::new();
    let mut first_line = None;
    let pattern_lower = pattern.to_lowercase();

    for (i, line) in content.lines().enumerate() {
        let line_lower = line.to_lowercase();
        if line_lower.contains(&pattern_lower)
            || levenshtein_distance(&pattern_lower, &line_lower) <= 3
        {
            if first_line.is_none() {
                first_line = Some(i + 1);
            }
            similar.push(line.to_string());
            if similar.len() >= 3 {
                break;
            }
        }
    }

    (similar, first_line)
}
