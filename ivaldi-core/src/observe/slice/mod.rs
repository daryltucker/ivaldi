//! # Slice Codebase — the lens system: one walk, one parse per file.
//!
//! One walk, one parse per file, N pure lens projections. Gives an agent the
//! full picture of a directory in a single trustable, capped, advisory-bearing
//! call, with every element addressable by `file` + `line_start`/`line_end`
//! so `read_file`/`edit_file` can drill in with the same selectors.

mod churn;
pub(crate) mod collect;
mod deps;
mod lenses;

use crate::{AdvisoryMessage, IvaldiResponse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Arguments for the slice_codebase tool
///
/// **Behavior**: Projects a directory through one or more "lenses" — tree
/// (annotated file tree), structural (flat symbol list), dependency
/// (architecture graph), docs (markdown structure + undocumented pubs),
/// shape (size/language histograms), churn (git hotspots) — from a single
/// walk and a single AST parse per file.
///
/// **Safety**: 10MB per-file shield; unsupported files are skipped with a
/// reason, never regex-guessed; `.agentignore` respected by default;
/// results capped by `limit`/`offset` and `IVALDI_MAX_CONTENT`.
///
/// **Usage**: Start with `lenses: ["tree"]` to understand a directory, add
/// `"structural"` or `"docs"` to drill into symbols and documentation debt.
///
/// **Examples**:
/// ```json
/// // Annotated tree of the current project
/// { "path": ".", "lenses": ["tree"] }
///
/// // Symbols + doc debt, first 50
/// { "path": "src", "lenses": ["structural", "docs"], "limit": 50 }
/// ```
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SliceCodebaseArgs {
    /// Path to slice (default: ".")
    #[serde(default = "default_root")]
    pub path: PathBuf,
    /// Maximum walk depth (default: 5)
    #[serde(default = "default_depth")]
    pub depth: usize,
    /// Lenses to project: "tree", "structural", "dependency", "docs", "shape", "churn"
    #[serde(default = "default_lenses")]
    pub lenses: Vec<String>,
    /// Maximum results per list-valued lens — structural, docs, shape's
    /// `largest`, churn (default: 0 = no limit; capped by
    /// IVALDI_MAX_CONTENT). The tree lens is one complete tree and is never
    /// cut: a `limit` with `tree` is reported in an advisory, not applied.
    #[serde(default)]
    pub limit: usize,
    /// Skip N results per list-valued lens (for pagination); not applied
    /// to the tree lens.
    #[serde(default)]
    pub offset: usize,
    /// Whether to respect .agentignore (default: true).
    /// A signal-to-noise filter, not a security boundary.
    #[serde(default = "default_true")]
    pub respect_agentignore: bool,
    /// Whether to enable usage/reference detection (vecq with_usages). Default false.
    #[serde(default)]
    pub enable_usages: bool,
}

fn default_root() -> PathBuf {
    PathBuf::from(".")
}
fn default_depth() -> usize {
    5
}
fn default_lenses() -> Vec<String> {
    vec!["tree".to_string()]
}
fn default_true() -> bool {
    true
}

const KNOWN_LENSES: [&str; 6] = ["tree", "structural", "dependency", "docs", "shape", "churn"];

/// Per-lens result cap mirroring search_code: min(agent limit, IVALDI_MAX_CONTENT).
/// 0 means uncapped.
fn effective_limit(limit: usize) -> usize {
    match std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        Some(max_content) => {
            if limit > 0 {
                limit.min(max_content)
            } else {
                max_content
            }
        }
        None => limit,
    }
}

/// Apply offset + effective limit to a list lens; returns (page, was_truncated).
fn paginate(
    items: Vec<serde_json::Value>,
    offset: usize,
    limit: usize,
) -> (Vec<serde_json::Value>, bool) {
    let start = offset.min(items.len());
    let mut page: Vec<serde_json::Value> = items.into_iter().skip(start).collect();
    let cap = effective_limit(limit);
    if cap > 0 && page.len() > cap {
        page.truncate(cap);
        (page, true)
    } else {
        (page, false)
    }
}

pub async fn slice_codebase(args: SliceCodebaseArgs) -> IvaldiResponse<serde_json::Value> {
    use crate::error::IvaldiError;

    for lens in &args.lenses {
        if !KNOWN_LENSES.contains(&lens.as_str()) {
            return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
                "Unknown lens: {}. Valid lenses: {}.",
                lens,
                KNOWN_LENSES.join(", ")
            )));
        }
    }
    if !args.path.is_dir() {
        return IvaldiResponse::from_error(IvaldiError::FileNotFound(args.path));
    }

    // One walk, one parse per file.
    let collection = collect::collect(&args).await;

    let mut out = serde_json::Map::new();
    let mut truncated_lenses: Vec<&str> = Vec::new();
    let mut returned: usize = 0; // tracks actual results across lenses
    let mut tree_not_paged = false;

    for lens in &args.lenses {
        match lens.as_str() {
            "tree" => {
                let tree_value = lenses::tree(&args.path, &collection);
                out.insert("tree".into(), tree_value);
                // Every node the tree carries below the root — directories
                // and files, parsed or skipped — is a returned result. Counting
                // parsed files only would report "Returned 0 results" over a
                // populated tree of directories and unsupported files.
                returned += collection.dirs.len() + collection.files.len();
                if args.limit > 0 || args.offset > 0 {
                    tree_not_paged = true;
                }
            }
            "structural" => {
                let (page, cut) =
                    paginate(lenses::structural(&collection), args.offset, args.limit);
                returned += page.len();
                if cut {
                    truncated_lenses.push("structural");
                }
                out.insert("structural".into(), serde_json::Value::Array(page));
            }
            "docs" => {
                let (markdown, elements, undocumented) = lenses::docs(&collection);
                let (elements, cut_elements) = paginate(elements, args.offset, args.limit);
                let (page, cut) = paginate(undocumented, args.offset, args.limit);
                returned += page.len() + elements.len();
                if cut || cut_elements {
                    truncated_lenses.push("docs");
                }
                out.insert(
                    "docs".into(),
                    serde_json::json!({
                        "markdown": markdown,
                        "markdown_elements": elements,
                        "undocumented_pubs": page,
                    }),
                );
            }
            "shape" => {
                let (largest_cut, shape) =
                    lenses::shape(&collection, args.offset, effective_limit(args.limit));
                if largest_cut {
                    truncated_lenses.push("shape");
                }
                out.insert("shape".into(), shape);
                returned += 1; // shape is one result object
            }
            "churn" => {
                let (cut, value) =
                    churn::churn(&args.path, args.offset, effective_limit(args.limit));
                if cut {
                    truncated_lenses.push("churn");
                }
                out.insert("churn".into(), value);
                returned += 1; // churn is one result object
            }
            "dependency" => {
                out.insert("dependency".into(), deps::dependency(&args).await);
                returned += 1; // dependency is one result object
            }
            _ => unreachable!("lens validated above"),
        }
    }

    let mut response = IvaldiResponse::success(serde_json::Value::Object(out));
    response = response.with_advisory(AdvisoryMessage::tool_info(format!(
        "Scanned {} files. Returned {} results. AST for {} supported, {} skipped.",
        collection.scanned_files,
        returned,
        collection.parsed_count(),
        collection.skipped_count(),
    )));
    if !truncated_lenses.is_empty() {
        response = response.with_advisory(AdvisoryMessage::tool_warn(format!(
            "Content truncated to {} results per lens ({}) — IVALDI_MAX_CONTENT cap or limit",
            effective_limit(args.limit),
            truncated_lenses.join(", "),
        )));
    }
    if tree_not_paged {
        // A silently honoured-then-ignored `limit` read as "the tree has
        // five files"; say what the cap applies to.
        response = response.with_advisory(AdvisoryMessage::tool_info(
            "limit/offset apply to the list lenses (structural, docs, shape, churn); the tree lens is returned complete.",
        ));
    }
    response
}

#[cfg(test)]
mod tests;
