use crate::IvaldiResponse;
use glob;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
mod query;
#[cfg(test)]
mod tests;

use crate::observe::vecq::{compact_calls, parse_with_spans, strip_positions};
use vecq::{FileType, query_json};

/// Arguments for the search_code tool
///
/// **Behavior**: Executes AST-aware structural queries (jq-style) against code files.
///
/// **Modes**:
/// - **Friendly Mode**: Use `category` (e.g., "functions") and `name_pattern` (regex) to find elements without writing jq.
/// - **Power Mode**: Use `query` (jq) for high-precision extraction. The
///   query runs against each file's AST (`.functions[]`, `.structs[]`, …;
///   element attributes live under `.attributes`, e.g.
///   `.attributes.visibility`). A file with none of the selected elements
///   is skipped and counted in an advisory; `.structs[]?` makes a
///   selector optional.
///
/// **Safety**:
/// - Max depth: 5 by default.
/// - Respects `.agentignore` (signal-to-noise filter). `.gitignore` only with `enable_gitignore: true`.
///
/// **Usage**: Use to locate function definitions, class structures, or specific imports across a project without reading every file.
///
/// **Examples (Code)**:
/// ```json
/// // Find all functions named "test_"
/// { "category": "functions", "name_pattern": "test_.*" }
///
/// // Find public structs
/// { "query": ".structs[] | select(.attributes.visibility == \"pub\")" }
/// ```
///
/// **Examples (Markdown)**:
/// ```json
/// // Find all level-2 headers
/// { "category": "headers" }
///
/// // Find unchecked checkboxes
/// { "category": "list_items", "name_pattern": ".*TODO.*" }
///
/// // Power query for code blocks
/// { "query": ".code_blocks[] | select(.language? == \"rust\")" }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchCodeArgs {
    /// Path to the file or directory to search
    pub path: PathBuf,

    /// AST Query (jq-style) (e.g., .functions[], .classes[], .structs[], .imports[], .variables[], .module.calls[]).
    /// If provided, this takes precedence (Power Mode).
    /// If omitted, use `category` and `name_pattern` (Friendly Mode).
    pub query: Option<String>,

    /// Friendly Mode: Category to search. Code: "functions", "classes", "structs",
    /// "enums", "traits", "implementations", "interfaces", "namespaces", "imports",
    /// "variables", "module", "blocks". Data: "pairs", "objects" (JSON), "tables",
    /// "entries" (TOML/YAML). Markdown: "headers", "list_items", "lists",
    /// "code_blocks", "paragraphs", "links", "images". There is no "comments"
    /// category: comments are trivia owned by elements, not elements.
    pub category: Option<String>,

    /// Friendly Mode: Regex to match name (e.g. "search_.*")
    pub name_pattern: Option<String>,

    /// Markdown only: keep results that sit directly under this heading path,
    /// outermost first (e.g. `["Title", "Tasks"]`). Elements of other file
    /// types never match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<Vec<String>>,

    /// Optional language override (e.g., "rust", "python")
    /// Only applies when searching a single file.
    pub language: Option<String>,

    /// Max depth for directory recursion (default: 5)
    #[serde(default = "default_depth")]
    pub depth: usize,

    /// Optional glob pattern to filter files in directory (e.g. "*.rs")
    pub pattern: Option<String>,

    /// Whether to respect .agentignore (default: true)
    /// .agentignore is a signal-to-noise filter, not a security boundary.
    /// Agents can bypass it with `respect_agentignore: false`.
    #[serde(default = "default_true")]
    pub respect_agentignore: bool,

    /// Whether to evaluate and restrict based on .gitignore (default: false)
    #[serde(default)]
    pub enable_gitignore: bool,

    /// Maximum results to return (default: 0 = no limit)
    /// Cannot exceed IVALDI_MAX_CONTENT if set.
    #[serde(default)]
    pub limit: usize,

    /// Skip N results (for pagination)
    #[serde(default)]
    pub offset: usize,
}

fn default_true() -> bool {
    true
}

fn default_depth() -> usize {
    5
}

pub use query::{CATEGORIES, Category, category_names};

pub async fn search_code(args: SearchCodeArgs) -> IvaldiResponse<serde_json::Value> {
    let path = args.path.clone();

    // 1. Collect Target Files
    let mut targets = Vec::new();

    if path.is_file() {
        targets.push(path);
    } else if path.is_dir() {
        // The one walk contract (slice::collect): hidden skipped,
        // .agentignore by default, .gitignore only when asked (L-15: this
        // used to apply .gitignore unconditionally).
        let glob = args
            .pattern
            .as_deref()
            .and_then(|p| glob::Pattern::new(p).ok());
        let (walked, _) = crate::observe::slice::collect::walk_with_gitignore(
            &path,
            args.depth,
            args.respect_agentignore,
            args.enable_gitignore,
        );
        for (p, _, _) in walked {
            if let Some(ref g) = glob
                && !g.matches_path(&p)
                && !p
                    .file_name()
                    .map(|n| g.matches_path(std::path::Path::new(n)))
                    .unwrap_or(false)
            {
                continue;
            }
            targets.push(p);
        }
    } else {
        return IvaldiResponse::error("io_error", format!("Path not found: {}", path.display()));
    }

    if targets.is_empty() {
        return IvaldiResponse::success(serde_json::Value::Array(Vec::new())).with_advisory(
            crate::AdvisoryMessage::tool_info("No matching files found to search."),
        );
    }

    // 2. Parse & Aggregate ("Slurp")
    let mut asts = Vec::new();
    let mut processed_count = 0;
    let single_file_mode = targets.len() == 1; // Capture len before move/borrow

    for target in &targets {
        // Skip binary check detailed logic for now, naive read
        if let Ok(content) = fs::read_to_string(target) {
            let ftype = if single_file_mode {
                // Single file: allow override
                if let Some(lang) = &args.language {
                    match lang.to_lowercase().as_str() {
                        "rust" | "rs" => FileType::Rust,
                        "python" | "py" => FileType::Python,
                        "go" => FileType::Go,
                        "c" => FileType::C,
                        "cpp" | "c++" => FileType::Cpp,
                        _ => FileType::from_path(target),
                    }
                } else {
                    FileType::from_path(target)
                }
            } else {
                // Batch: auto-detect
                FileType::from_path(target)
            };

            // Optimization: Skip unsupported types to reduce noise
            if ftype == FileType::Unknown {
                continue;
            }

            // User expects "Are there any functions...".
            // If we just aggregate ASTs: `[.functions[]]` -> flattened?
            // Let's follow vecq's `slurp` behavior: Array of AST Roots.
            if let Ok(json) = parse_with_spans(&content, ftype).await {
                // Tag with filename for context in results
                let mut annotated = json;
                if let Some(obj) = annotated.as_object_mut() {
                    obj.insert(
                        "file".to_string(),
                        serde_json::json!(target.to_string_lossy()),
                    );
                }
                asts.push(annotated);
                processed_count += 1;
            }
        }
    }

    // 3. Query — the query string, run per file.
    let query_string = match query::build_query(&args) {
        Ok(q) => q,
        Err(resp) => return *resp,
    };

    // Each file's AST is queried on its own (as a one-element slurp, so the
    // `.[] |` prefix still applies). Run once over the whole slurped array,
    // a power-mode `.structs[]` aborted the call with a null error as soon
    // as one file — a README, a config — had no `structs` key. A
    // file the query fails on is skipped and counted; a query that fails
    // on every file is still a loud query error.
    let mut results: Vec<serde_json::Value> = Vec::new();
    let mut query_failed: Vec<(String, String)> = Vec::new();
    let file_count = asts.len();
    for ast in asts {
        let file = ast
            .get("file")
            .and_then(|f| f.as_str())
            .unwrap_or("")
            .to_string();
        let root = serde_json::Value::Array(vec![ast]);
        match query_json(&root, &query_string) {
            Ok(r) => results.extend(r),
            Err(e) => query_failed.push((file, e.to_string())),
        }
    }
    if file_count > 0 && query_failed.len() == file_count {
        let (file, error) = &query_failed[0];
        return IvaldiResponse::error(
            "query_error",
            format!("{} (on every file; first: {})", error, file),
        );
    }
    if let Some(section) = &args.section {
        let wanted: Vec<String> = section.iter().map(|s| s.trim().to_string()).collect();
        results.retain(|node| {
            crate::markdown::sections::heading_path(node).as_deref() == Some(&wanted)
        });
    }
    // Agents never see byte offsets: lines stay, `source` and call
    // offsets go.
    results.iter_mut().for_each(strip_positions);
    if args.query.is_none() {
        results.iter_mut().for_each(compact_calls);
    }

    // Apply offset
    let start = std::cmp::min(args.offset, results.len());
    let mut results: Vec<serde_json::Value> = results.into_iter().skip(start).collect();

    // Apply limit (with IVALDI_MAX_CONTENT cap)
    let effective_limit = if let Some(max_content) = std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        let agent_limit = if args.limit > 0 {
            args.limit
        } else {
            max_content
        };
        std::cmp::min(agent_limit, max_content)
    } else if args.limit > 0 {
        args.limit
    } else {
        results.len()
    };

    let mut was_limited = false;
    let results_len = results.len();
    if effective_limit > 0 && results_len > effective_limit {
        results.truncate(effective_limit);
        was_limited = true;
    }

    // 4. Return with advisory
    let final_results = results;
    let returned_count = final_results.len();
    let mut response = IvaldiResponse::success(serde_json::Value::Array(final_results));

    // Add advisory about truncation if needed
    #[allow(clippy::collapsible_if)]
    if let Some(max_content) = std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        if args.limit > 0 && args.limit > max_content {
            response = response.with_advisory(crate::AdvisoryMessage::tool_warn(format!(
                "Requested limit {} exceeds IVALDI_MAX_CONTENT={}. Capped.",
                args.limit, max_content
            )));
        }
    }

    if was_limited {
        response = response.with_advisory(crate::AdvisoryMessage::tool_warn(format!(
            "Content truncated to {} results (IVALDI_MAX_CONTENT cap or limit)",
            effective_limit
        )));
    }

    if returned_count > 0 {
        response = response.with_advisory(crate::AdvisoryMessage::tool_info(format!(
            "Scanned {} files. Returned {} results.",
            processed_count, returned_count
        )));
    } else {
        response = response.with_advisory(crate::AdvisoryMessage::tool_info(format!(
            "Scanned {} files. Query returned 0 matches.",
            processed_count
        )));
    }
    if !query_failed.is_empty() {
        let (file, error) = &query_failed[0];
        response = response.with_advisory(crate::AdvisoryMessage::tool_info(format!(
            "Query skipped {} of {} files that have no such elements (first: {}: {}). Use `[]?` (e.g. `.structs[]?`) to make a selector optional.",
            query_failed.len(),
            processed_count,
            file,
            error
        )));
    }
    for adv in crate::util::agentignore::walk_advisories(
        &args.path,
        args.respect_agentignore,
        &targets,
        results_len,
    ) {
        response = response.with_advisory(adv);
    }

    response
}
