//! # rename_symbol — plan the file set, then one masked rename per file
//!
//! ## PURPOSE
//! Rename a symbol (definition and every reference) in one file, under a
//! directory, or across the project. Scopes differ only in WHICH files are
//! touched; inside each file the same masked, word-boundary replace runs
//! (`mask.rs`), so string literals and comment trivia survive everywhere.
//!
//! ## WHY A PLAN
//! The server must gate every file a rename will write (Cedar `forbid` on
//! a path), and the agent must get all-or-nothing semantics. So the work is
//! split: [`plan`] reads and rewrites in memory and lists the files;
//! [`apply`] writes them, journaled one entry per file, rolling back on a
//! failure. The old code renamed only the named element's span by default
//! ("scope omitted" was not file scope), reported success, and left every
//! caller broken.
//!
//! ## FILE DISCOVERY
//! `directory`/`project` scopes ask `trace_symbol` which files define,
//! call or import the name (vecq references, `.agentignore` respected,
//! Markdown/text skipped). A file the walk could not parse is a rename it
//! might miss, so the whole rename is refused rather than run short.

mod apply;
mod mask;
pub use apply::apply;

use super::types::{RenameScope, RenameSymbolArgs};
use crate::advisory::AdvisoryMessage;
use crate::error::IvaldiError;
use crate::observe::vecq::parse_with_spans;
use crate::observe::{TraceSymbolArgs, trace_symbol};
use crate::response::IvaldiResponse;
use crate::undo::Journal;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use vecq::{FileType, query_json};

/// Result of a rename_symbol operation.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RenameResult {
    pub files_modified: usize,
    /// Sites rewritten across every file (definitions and references).
    pub symbols_renamed: usize,
    /// Journal events this rename created — one per written file (the
    /// journal is an event log; every write is exactly one event). This
    /// is NOT a count of disk snapshots: the git-ignore snapshot gate
    /// copies only files git does not ignore into `.ivaldi/backups/`
    /// (a `snapshot_skipped` advisory per skipped file). The transaction
    /// holds each file's pre-rename bytes in memory regardless, so a
    /// failed batch rolls back even a git-ignored file. The field used to
    /// be called `backups_created` while counting exactly these files —
    /// a name that claimed disk backups the snapshot gate never made.
    pub files_journaled: usize,
    pub scope: RenameScope,
    pub files: Vec<FileRename>,
}

/// One file the rename touched.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileRename {
    pub path: PathBuf,
    pub sites: usize,
    /// `masked` (AST-backed: strings and trivia protected) or
    /// `word_boundary` (unsupported file type: boundary guard only).
    pub method: String,
}

/// A file the plan will write.
#[derive(Clone, Debug)]
pub struct PlannedFile {
    pub path: PathBuf,
    pub original: String,
    pub content: String,
    pub sites: usize,
    pub method: &'static str,
    /// Element kinds that carry the name in this file (`function`, `variable`, …).
    pub kinds: Vec<String>,
}

/// Everything [`apply`] needs: the files, rewritten in memory, plus the
/// advisories the planning produced.
#[derive(Debug)]
pub struct RenamePlan {
    pub scope: RenameScope,
    pub files: Vec<PlannedFile>,
    pub advisories: Vec<AdvisoryMessage>,
}

impl RenamePlan {
    /// Every path the plan will write — what the policy gate checks.
    pub fn targets(&self) -> Vec<PathBuf> {
        self.files.iter().map(|f| f.path.clone()).collect()
    }
}

/// Plan + apply in one call (core tests and the CLI).
pub async fn rename_symbol(
    root: &Path,
    args: RenameSymbolArgs,
    journal: &Journal,
) -> IvaldiResponse<RenameResult> {
    match plan(root, &args).await {
        Ok(plan) => apply(root, &args, plan, journal),
        Err(e) => IvaldiResponse::from_error(e),
    }
}

/// Resolve the scope, discover the files, rewrite each in memory.
pub async fn plan(root: &Path, args: &RenameSymbolArgs) -> Result<RenamePlan, IvaldiError> {
    if args.old_name.trim().is_empty() || args.new_name.trim().is_empty() {
        return Err(IvaldiError::InvalidArgument(
            "rename_symbol: old_name and new_name are both required".into(),
        ));
    }
    if args.old_name == args.new_name {
        return Err(IvaldiError::InvalidArgument(format!(
            "rename_symbol: old_name and new_name are both '{}'; nothing to rename",
            args.old_name
        )));
    }
    let scope = args.scope.unwrap_or_default();
    let path = if Path::new(&args.path).is_absolute() {
        PathBuf::from(&args.path)
    } else {
        root.join(&args.path)
    };
    if !path.exists() {
        return Err(IvaldiError::FileNotFound(path));
    }

    let (walk_root, anchor) = match scope {
        RenameScope::File => {
            if path.is_dir() {
                return Err(IvaldiError::InvalidArgument(format!(
                    "rename_symbol: '{}' is a directory; scope 'file' renames inside one file. Use scope 'directory' to rename across the files under it.",
                    path.display()
                )));
            }
            (None, Some(path))
        }
        RenameScope::Directory => {
            if path.is_dir() {
                (Some(path), None)
            } else {
                let parent = path.parent().unwrap_or(root).to_path_buf();
                (Some(parent), Some(path))
            }
        }
        RenameScope::Project => (Some(root.to_path_buf()), path.is_file().then_some(path)),
    };

    let mut files: BTreeSet<PathBuf> = BTreeSet::new();
    if let Some(anchor) = anchor {
        files.insert(anchor);
    }
    if let Some(walk_root) = &walk_root {
        files.extend(discover(walk_root, &args.old_name).await?);
    }

    let mut planned = Vec::new();
    let mut advisories = Vec::new();
    for file in files {
        if let Some(p) = plan_file(&file, args, &mut advisories).await? {
            planned.push(p);
        }
    }
    if planned.is_empty() {
        let where_ = match &walk_root {
            Some(r) => format!("under {}", r.display()),
            None => format!("in {}", args.path),
        };
        return Err(IvaldiError::Query(format!(
            "Symbol '{}' not found {} (no definition, call or import carries it)",
            args.old_name, where_
        )));
    }
    check_symbol_type(args, &planned, &mut advisories)?;
    Ok(RenamePlan {
        scope,
        files: planned,
        advisories,
    })
}

/// Files under `walk_root` that define, call or import `name`, found by
/// the trace walk. An unparsed file is a possible missed rename → refuse.
async fn discover(walk_root: &Path, name: &str) -> Result<Vec<PathBuf>, IvaldiError> {
    let trace = trace_symbol(TraceSymbolArgs {
        path: walk_root.to_path_buf(),
        name: name.to_string(),
        hops: 1,
        depth: 5,
        respect_agentignore: true,
        limit: 0,
        offset: 0,
    })
    .await;
    let trace = match trace.content {
        Some(t) if !trace.is_error => t,
        _ => {
            return Err(IvaldiError::Refactoring(format!(
                "could not trace '{}' under {}: {}",
                name,
                walk_root.display(),
                trace
                    .error
                    .map(|e| e.message)
                    .unwrap_or_else(|| "no result".into())
            )));
        }
    };
    if !trace.failed.is_empty() {
        let list: Vec<String> = trace
            .failed
            .iter()
            .map(|f| format!("{} ({})", f.file, f.error))
            .collect();
        return Err(IvaldiError::Refactoring(format!(
            "{} file(s) under {} could not be parsed and may reference '{}'; nothing was renamed: {}",
            list.len(),
            walk_root.display(),
            name,
            list.join(", ")
        )));
    }
    let mut out = Vec::new();
    for def in &trace.definitions {
        out.push(walk_root.join(&def.file));
    }
    for refs in &trace.references {
        out.push(walk_root.join(&refs.file));
    }
    Ok(out)
}

/// Rewrite one file in memory. `None` when the name does not occur at a
/// rename site in it (the trace matched by path tail, e.g. `other::name`).
async fn plan_file(
    path: &Path,
    args: &RenameSymbolArgs,
    advisories: &mut Vec<AdvisoryMessage>,
) -> Result<Option<PlannedFile>, IvaldiError> {
    let original = std::fs::read_to_string(path).map_err(|e| {
        IvaldiError::Io(std::io::Error::new(
            e.kind(),
            format!("{}: {}", path.display(), e),
        ))
    })?;
    let file_type = FileType::from_path(path);
    let ast_backed = vecq::is_file_type_supported(file_type) && file_type != FileType::Text;
    let (content, sites, method, kinds) = if ast_backed {
        let json = parse_with_spans(&original, file_type).await.map_err(|e| {
            IvaldiError::Query(format!("vecq could not parse {}: {}", path.display(), e))
        })?;
        let kinds = element_kinds(&json, &args.old_name);
        let protected = mask::collect_protected_regions(&json);
        let (content, sites) =
            mask::replace_outside_masked(&original, &args.old_name, &args.new_name, &protected);
        (content, sites, "masked", kinds)
    } else {
        let (content, sites) =
            mask::replace_outside_masked(&original, &args.old_name, &args.new_name, &[]);
        if sites > 0 {
            advisories.push(AdvisoryMessage::tool_warn(serde_json::json!({
                "issue": "hammer_fallback",
                "file": path.display().to_string(),
                "message": "No parser for this file type: the rename matched whole words only; string literals and comments were not protected.",
                "suggestion": "Use edit_file with an anchor for sensitive changes in unsupported file types.",
            })));
        }
        (content, sites, "word_boundary", Vec::new())
    };
    if sites == 0 {
        return Ok(None);
    }
    Ok(Some(PlannedFile {
        path: path.to_path_buf(),
        original,
        content,
        sites,
        method,
        kinds,
    }))
}

/// The element kinds carrying `name` in a parsed file (`function`,
/// `struct`, `variable`, …), for `symbol_type` validation.
fn element_kinds(json: &serde_json::Value, name: &str) -> Vec<String> {
    let query = format!(".. | select(.name? == \"{}\") | .type", name);
    let mut kinds: Vec<String> = query_json(json, &query)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    kinds.sort();
    kinds.dedup();
    kinds
}

/// `symbol_type` is a check, not a filter: the rename is by name. When no
/// element of that kind carries the name anywhere in the plan, refuse;
/// when other kinds share the name, say so.
fn check_symbol_type(
    args: &RenameSymbolArgs,
    planned: &[PlannedFile],
    advisories: &mut Vec<AdvisoryMessage>,
) -> Result<(), IvaldiError> {
    let all_kinds: BTreeSet<&str> = planned
        .iter()
        .flat_map(|f| f.kinds.iter().map(String::as_str))
        .collect();
    if let Some(wanted) = args.symbol_type.as_deref().filter(|t| *t != "any") {
        let matches = all_kinds.iter().any(|k| kind_matches(k, wanted));
        if !matches && !all_kinds.is_empty() {
            return Err(IvaldiError::Query(format!(
                "no {} named '{}' (the name belongs to: {})",
                wanted,
                args.old_name,
                all_kinds.into_iter().collect::<Vec<_>>().join(", ")
            )));
        }
        let others: Vec<&str> = all_kinds
            .iter()
            .copied()
            .filter(|k| !kind_matches(k, wanted))
            .collect();
        if !others.is_empty() {
            advisories.push(AdvisoryMessage::tool_warn(serde_json::json!({
                "issue": "also_renamed",
                "message": format!("'{}' is also a {} — renaming is by name (vecq has no type information), so those were renamed too.", args.old_name, others.join("/")),
                "kinds": others,
            })));
        }
    }
    Ok(())
}

fn kind_matches(kind: &str, wanted: &str) -> bool {
    match wanted {
        "function" => kind == "function",
        "struct" | "class" => kind == "struct" || kind == "class",
        "variable" => matches!(kind, "variable" | "constant" | "static"),
        "import" => kind == "import",
        other => kind == other,
    }
}
