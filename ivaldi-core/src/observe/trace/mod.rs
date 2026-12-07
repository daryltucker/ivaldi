//! # trace_symbol — follow a symbol across files without grep
//!
//! ## PURPOSE
//! "Look at a function, traverse it across files, to the other parts of the
//! code so you don't have to grep the codebase": where a name is defined,
//! every call site and import grouped by file, what the definition calls,
//! and (optionally) who calls the callers.
//!
//! ## PRIMITIVE
//! vecq `calls[]` per scope and `references_in` (name matching by path
//! head/tail, no type resolution — ivaldi groups by name and shows the
//! crumbtrail; disambiguation is the agent's reading).
//!
//! ## KEY TYPES
//! - `TraceSymbolArgs` — `{ path, name, hops, limit, offset }`
//! - `Trace` — definitions, references by file, callees, callers

mod types;
mod walk;

use crate::{AdvisoryMessage, IvaldiResponse};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub use types::{Definition, FileReferences, Trace, TracedCall};

/// Arguments for the trace_symbol tool
///
/// **Behavior**: Follows a symbol across a file or directory: where it is
/// defined, every call site and import (grouped by file, each with its
/// enclosing scope and the call text), what the definition itself calls,
/// and — with `hops: 2` — the callers of its callers. Name-based (vecq has
/// no type information): `x.alpha()` counts as a use of `alpha` whatever
/// `x` is; the crumbtrail tells you which one.
///
/// **Safety**: one walk, one parse per file; `.agentignore` respected by
/// default; 10 MB per-file shield; results capped by `limit`/`offset` and
/// `IVALDI_MAX_CONTENT`; advisory reports `Scanned N files, M references`.
///
/// **Usage**: After `read_file --query` shows a function's `calls`, trace
/// one of them here instead of grepping. Then `edit_file --query` the
/// definition and the call sites it lists.
///
/// **Example**: `{ "path": "src", "name": "connect" }`
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TraceSymbolArgs {
    /// File or directory to search (default: ".")
    #[serde(default = "default_root")]
    pub path: PathBuf,
    /// The symbol: a bare name (`alpha`) or a dotted path (`sqlite3.connect`)
    pub name: String,
    /// 1 = definition + references + callees; 2 = also the callers of each
    /// caller (default: 1)
    #[serde(default = "default_hops")]
    pub hops: usize,
    /// Maximum walk depth (default: 5)
    #[serde(default = "default_depth")]
    pub depth: usize,
    /// Whether to respect .agentignore (default: true)
    #[serde(default = "default_true")]
    pub respect_agentignore: bool,
    /// Maximum references to return (default: 0 = no limit; capped by IVALDI_MAX_CONTENT)
    #[serde(default)]
    pub limit: usize,
    /// Skip N references (pagination)
    #[serde(default)]
    pub offset: usize,
}

fn default_root() -> PathBuf {
    PathBuf::from(".")
}
fn default_hops() -> usize {
    1
}
fn default_depth() -> usize {
    5
}
fn default_true() -> bool {
    true
}

/// Effective reference cap: min(agent limit, IVALDI_MAX_CONTENT); 0 = none.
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

pub async fn trace_symbol(args: TraceSymbolArgs) -> IvaldiResponse<Trace> {
    use crate::error::IvaldiError;
    if args.name.trim().is_empty() {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
            "`name` is required: the symbol to follow".into(),
        ));
    }
    if !(1..=2).contains(&args.hops) {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
            "`hops` is 1 (definition, references, callees) or 2 (plus callers of callers)".into(),
        ));
    }
    if !args.path.exists() {
        return IvaldiResponse::from_error(IvaldiError::FileNotFound(args.path));
    }

    let (mut trace, walked) = walk::trace(&args).await;
    let total_refs = trace.reference_count();
    let cap = effective_limit(args.limit);
    let truncated = trace.paginate(args.offset, cap);
    // The cap bounds every list an agent reads, callees included: a limit
    // of 10 that returned 28 callees was a cap in name only.
    let total_callees = trace.callees.len();
    let callees_cut = cap > 0 && total_callees > cap;
    if callees_cut {
        trace.callees.truncate(cap);
    }

    let mut advisories = vec![AdvisoryMessage::tool_info(format!(
        "Scanned {} files, {} references",
        trace.files_scanned, total_refs
    ))];
    if truncated {
        advisories.push(AdvisoryMessage::tool_warn(format!(
            "References truncated to {} (limit or IVALDI_MAX_CONTENT); use `offset` to page.",
            cap
        )));
    }
    if callees_cut {
        advisories.push(AdvisoryMessage::tool_warn(format!(
            "Callees truncated to {} of {} (limit or IVALDI_MAX_CONTENT); read_file --query the definition for its full `calls`.",
            cap, total_callees
        )));
    }
    if trace.definitions.is_empty() {
        advisories.push(AdvisoryMessage::tool_info(format!(
            "No definition of `{}` under {}; references only (the definition may be outside the path or in a dependency).",
            args.name,
            args.path.display()
        )));
    }
    if !trace.failed.is_empty() {
        advisories.push(AdvisoryMessage::tool_warn(serde_json::json!({
            "message": "Some files could not be parsed and were not searched; a search that quietly missed a file is a wrong answer.",
            "failed": trace.failed,
        })));
    }
    advisories.extend(crate::util::agentignore::walk_advisories(
        &args.path,
        args.respect_agentignore,
        &walked,
        total_refs + trace.definitions.len(),
    ));
    IvaldiResponse::success_with_advisory(trace, advisories)
}
