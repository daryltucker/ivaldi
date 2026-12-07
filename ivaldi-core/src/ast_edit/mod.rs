//! # AST-Based Editing (The Scalpel)
//!
//! ## PURPOSE
//! Provides surgical file editing by targeting AST elements, literal anchors,
//! grep patterns, or line ranges.
//!
//! ## PHILOSOPHY
//! - **Stability**: Elements and anchors are more stable than line numbers.
//! - **Precision**: Target exactly what you mean (e.g., "fn main").
//! - **Bytes, not lines**: a `query` resolves to the element's byte span
//!   from vecq; the splice is byte-exact, so a Markdown item's neighbours
//!   and a method's indentation are never touched. An element without a span
//!   is a loud refusal, never a line fallback.
//! - **Uniqueness is the safety property**: every selector must resolve to
//!   exactly one site, or the edit is refused with rich context.
//! - **Resolve-then-apply**: selectors are resolved against the ORIGINAL
//!   buffer, then applied in one descending pass — an applied edit can never
//!   invalidate another edit's addressing.
//! - **Crime Scene**: On failure, provide rich context for self-correction.

pub mod anchor;
mod context;
mod resolve;
pub mod span;
pub(crate) use resolve::resolve_lines;
#[cfg(test)]
mod tests;

use anyhow::{Result, anyhow};
use serde_json::Value;
use vecq::FileType;

use crate::heuristics::edit::{
    AmbiguousContext, AnchorAmbiguousContext, AnchorNoMatchContext, CONTEXT_RADIUS,
    GrepAmbiguousContext, GrepNoMatchContext, NoMatchContext, PartialMatch, context_window,
};
use crate::observe::vecq::{ElementSpan, element_label, parse_with_spans, span_of};

/// Result of an edit operation with rich error context
pub type RichEditResult = Result<EditOutcome, RichEditError>;

/// Success outcome of an edit operation
#[derive(Debug, Clone)]
pub struct EditOutcome {
    /// Resulting file content after modification
    pub content: String,
    /// List of "Smart Surgery" heuristics that were triggered (e.g., "anchor_trimming")
    pub heuristics_triggered: Vec<String>,
    /// Where the edit landed, for the human reading along (lines + column).
    pub sites: Vec<EditSite>,
    /// Selector kinds that addressed the edit, journaled (`query`, `anchor`, …).
    pub selector_kinds: Vec<&'static str>,
}

impl EditOutcome {
    /// Distinct selector kinds, comma-joined, for the journal entry.
    pub fn selector_kinds(&self) -> String {
        let mut kinds: Vec<&str> = Vec::new();
        for k in &self.selector_kinds {
            if !kinds.contains(k) {
                kinds.push(k);
            }
        }
        kinds.join(",")
    }
}

/// Where one resolved edit landed in the original file.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EditSite {
    /// The element that was edited (`function alpha`), when a `query` chose it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    pub line_start: usize,
    pub line_end: usize,
    pub column_start: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indent_mismatch: Option<IndentMismatch>,
}

/// Rich error types for edit operations with Crime Scene context
#[derive(Debug, thiserror::Error)]
pub enum RichEditError {
    #[error("No nodes matched query")]
    NoMatch(Box<NoMatchContext>),

    #[error("Ambiguous edit: multiple nodes matched query")]
    Ambiguous(Box<AmbiguousContext>),

    #[error("Invalid line range: {0}")]
    InvalidLineRange(String),

    #[error("No line matched grep pattern")]
    GrepNoMatch(Box<GrepNoMatchContext>),

    #[error("Ambiguous edit: multiple lines matched grep pattern")]
    GrepAmbiguous(Box<GrepAmbiguousContext>),

    #[error("Anchor text not found in file")]
    AnchorNoMatch(Box<AnchorNoMatchContext>),

    #[error("Ambiguous edit: anchor matched multiple times")]
    AnchorAmbiguous(Box<AnchorAmbiguousContext>),

    #[error("Overlapping edits: {0}")]
    OverlappingEdits(String),

    /// vecq returned the element without a byte span. Refused loudly rather
    /// than spliced by line: a missing span is never a line fallback.
    #[error("Element {element} matched by {query} has no source span; refusing a line fallback")]
    MissingSpan {
        query: String,
        element: String,
        context_window: Vec<String>,
    },

    #[error(
        "Indentation mismatch: replacement has {0} spaces, target has {1} spaces. Write at indent 0 (tool shifts) or at exact target indent ({1} spaces)."
    )]
    IndentationMismatch(usize, usize),

    #[error("Vecq error: {0}")]
    Vecq(#[from] vecq::error::VecqError),

    #[error("Anyhow error: {0}")]
    Anyhow(#[from] anyhow::Error),
}

/// Selection method for editing.
#[derive(Debug, Clone)]
pub enum EditSelector {
    /// Target by vecq query (AST)
    Node(String),
    /// Target by vecq query, restricted to the elements directly under a
    /// Markdown heading path: `section: ["Title", "Tasks"]` names the content
    /// under that heading path.
    NodeInSection(String, Vec<String>),
    /// Target by grep pattern
    Grep(String),
    /// Target by exact line range (1-indexed)
    Lines(usize, usize),
    /// Target by literal anchor text — must match exactly once: exact text
    /// match, uniqueness enforced.
    Anchor(String),
}

/// A selector resolved against the ORIGINAL buffer: a byte span plus the
/// final replacement text (heuristics already applied). Applying one
/// ResolvedEdit cannot invalidate another whose span starts earlier.
#[derive(Debug, Clone)]
pub struct ResolvedEdit {
    pub start_byte: usize,
    /// Exclusive
    pub end_byte: usize,
    pub replacement_text: String,
    pub heuristics_triggered: Vec<String>,
    /// 1-indexed, for error messages and overlap reporting
    pub start_line: usize,
    pub end_line: usize,
    /// 1-indexed byte column of the first replaced byte (1 for line edits)
    pub column_start: usize,
    /// Label of the element a `query` resolved to (None for other selectors)
    pub site: Option<String>,
    /// Which selector kind addressed this edit (`query`, `query+section`,
    /// `anchor`, `grep`, `lines`, `list_item`, `section`) — journaled.
    pub selector_kind: &'static str,
    /// `query` edits only: the replacement's continuation lines sit left of
    /// the element they replace (reported, never corrected).
    pub indent_mismatch: Option<IndentMismatch>,
}

/// Minimum leading-whitespace width of the continuation lines: what the
/// element had (or its own indent, for a one-line element) vs. what was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct IndentMismatch {
    pub expected: usize,
    pub found: usize,
}

impl ResolvedEdit {
    pub fn site(&self) -> EditSite {
        EditSite {
            element: self.site.clone(),
            line_start: self.start_line,
            line_end: self.end_line,
            column_start: self.column_start,
            indent_mismatch: self.indent_mismatch,
        }
    }
}

/// Perform a surgical edit on a file.
pub async fn edit_content(
    content: &str,
    file_type: FileType,
    selector: EditSelector,
    replacement: &str,
) -> RichEditResult {
    let resolved = resolve_edit(content, file_type, selector, replacement).await?;
    let sites = vec![resolved.site()];
    let selector_kinds = vec![resolved.selector_kind];
    let (new_content, heuristics) = apply_edits(content, vec![resolved])?;
    Ok(EditOutcome {
        content: new_content,
        heuristics_triggered: heuristics,
        sites,
        selector_kinds,
    })
}

/// Resolve a selector against the original buffer without applying it.
pub async fn resolve_edit(
    content: &str,
    file_type: FileType,
    selector: EditSelector,
    replacement: &str,
) -> Result<ResolvedEdit, RichEditError> {
    match selector {
        EditSelector::Node(query) => {
            let (element_span, label) = resolve_node(content, file_type, &query, None).await?;
            Ok(span::resolve_span(
                content,
                &element_span,
                replacement,
                label,
            ))
        }
        EditSelector::NodeInSection(query, section) => {
            let (element_span, label) =
                resolve_node(content, file_type, &query, Some(&section)).await?;
            let mut resolved = span::resolve_span(content, &element_span, replacement, label);
            resolved.selector_kind = "query+section";
            Ok(resolved)
        }
        EditSelector::Lines(start, end) => {
            let mut resolved = resolve_lines(content, start, end, replacement, true)?;
            resolved.selector_kind = "lines";
            Ok(resolved)
        }
        EditSelector::Grep(pattern) => {
            resolve_grep(content, &pattern, replacement).map_err(|e| label_file_type(e, file_type))
        }
        EditSelector::Anchor(anchor_text) => {
            anchor::resolve_anchor(content, &anchor_text, replacement)
                .map_err(|e| label_file_type(e, file_type))
        }
    }
}

/// Text selectors resolve without a parser, so their refusals cannot know the
/// file type; this does (L-10: a `.rs` refusal used to say `"text"`).
fn label_file_type(mut err: RichEditError, file_type: FileType) -> RichEditError {
    let label = file_type.to_string();
    match &mut err {
        RichEditError::AnchorNoMatch(c) => c.file_info.file_type = label,
        RichEditError::AnchorAmbiguous(c) => c.file_info.file_type = label,
        RichEditError::GrepNoMatch(c) => c.file_info.file_type = label,
        RichEditError::GrepAmbiguous(c) => c.file_info.file_type = label,
        _ => {}
    }
    err
}

/// Apply resolved edits in one pass, descending by start offset.
/// Overlapping spans are a hard error (contradictory instructions).
pub fn apply_edits(
    content: &str,
    mut edits: Vec<ResolvedEdit>,
) -> Result<(String, Vec<String>), RichEditError> {
    edits.sort_by_key(|e| (e.start_byte, e.end_byte));
    for pair in edits.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        let overlaps =
            b.start_byte < a.end_byte || (a.start_byte == b.start_byte && a.end_byte == b.end_byte);
        if overlaps {
            return Err(RichEditError::OverlappingEdits(format!(
                "edit at lines {}-{} overlaps edit at lines {}-{}",
                a.start_line, a.end_line, b.start_line, b.end_line
            )));
        }
    }

    let mut result = content.to_string();
    let mut heuristics = Vec::new();
    for edit in edits.iter().rev() {
        result.replace_range(edit.start_byte..edit.end_byte, &edit.replacement_text);
        heuristics.extend(edit.heuristics_triggered.iter().cloned());
    }
    Ok((result, heuristics))
}

/// Resolve a vecq query to exactly one element's byte span (+ its label).
/// With `section`, only elements directly under that Markdown heading path
/// count; a section that is not in the file is refused with the real paths.
async fn resolve_node(
    content: &str,
    file_type: FileType,
    query: &str,
    section: Option<&[String]>,
) -> Result<(ElementSpan, String), RichEditError> {
    let json = parse_with_spans(content, file_type).await?;
    let mut results = vecq::query_json(&json, query)?;
    if let Some(section) = section {
        if file_type != FileType::Markdown {
            return Err(RichEditError::Anyhow(anyhow!(
                "`section` addresses Markdown heading paths; this file is {}",
                file_type
            )));
        }
        let scope = crate::markdown::resolve_section(&json, section)
            .map_err(|refusal| anyhow!("{}", refusal.message()))?;
        results.retain(|node| scope.contains_direct(node));
    }

    if results.is_empty() {
        let ctx = context::build_no_match_context(query, file_type, content, &json).await?;
        return Err(RichEditError::NoMatch(Box::new(ctx)));
    }
    if results.len() > 1 {
        let ctx = context::build_ambiguous_context(query, file_type, content, &results).await?;
        return Err(RichEditError::Ambiguous(Box::new(ctx)));
    }

    let node = &results[0];
    let label = element_label(node);
    match span_of(node) {
        Some(element_span) => Ok((element_span, label)),
        None => {
            let line = node
                .get("line_start")
                .and_then(|v: &Value| v.as_u64())
                .unwrap_or(1) as usize;
            Err(RichEditError::MissingSpan {
                query: query.to_string(),
                element: label,
                context_window: context_window(content, line, CONTEXT_RADIUS),
            })
        }
    }
}

fn resolve_grep(
    content: &str,
    pattern: &str,
    replacement: &str,
) -> Result<ResolvedEdit, RichEditError> {
    let regex = regex::Regex::new(pattern).map_err(|e| anyhow!("Invalid regex pattern: {}", e))?;

    let mut matches = Vec::new();
    let mut partial_matches = Vec::new();

    for (i, line) in content.lines().enumerate() {
        if regex.is_match(line) {
            matches.push((i + 1, line.to_string()));
        } else if line.to_lowercase().contains(&pattern.to_lowercase()) {
            // Partial match (case-insensitive substring)
            partial_matches.push(PartialMatch {
                line: i + 1,
                content: line.to_string(),
                match_type: "case_insensitive".to_string(),
            });
        }
    }

    if matches.is_empty() {
        return Err(RichEditError::GrepNoMatch(Box::new(
            context::build_grep_no_match_context(pattern, content, partial_matches),
        )));
    }

    if matches.len() > 1 {
        return Err(RichEditError::GrepAmbiguous(Box::new(
            context::build_grep_ambiguous_context(pattern, content, matches),
        )));
    }

    let (line, _) = matches[0];
    let mut resolved = resolve_lines(content, line, line, replacement, false)?;
    resolved.selector_kind = "grep";

    // Heuristic: if grep matched 1 line but replacement is multi-line, note it
    if replacement.lines().count() > 1 {
        resolved
            .heuristics_triggered
            .push("grep_multi_line_replacement".to_string());
    }
    Ok(resolved)
}
