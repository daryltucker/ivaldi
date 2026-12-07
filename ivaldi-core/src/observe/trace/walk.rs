//! The walk + parse behind trace_symbol.

use super::TraceSymbolArgs;
use super::types::{Callee, Caller, Definition, FailedFile, FileReferences, Trace, TracedCall};
use crate::observe::slice::collect::{MAX_FILE_BYTES_PUBLIC, walk};
use std::collections::BTreeMap;
use std::path::Path;
use vecq::{DocumentElement, ElementType, FileType, ParsedDocument, references_in};

/// Element types that define a name an agent would trace.
fn is_definition(kind: &ElementType) -> bool {
    matches!(
        kind,
        ElementType::Function
            | ElementType::Class
            | ElementType::Struct
            | ElementType::Enum
            | ElementType::Union
            | ElementType::Trait
            | ElementType::Interface
            | ElementType::Variable
            | ElementType::Constant
            | ElementType::TypeAlias
            | ElementType::Macro
            | ElementType::Namespace
            | ElementType::Kernel
            | ElementType::DeviceFunction
    )
}

/// The last segment of a dotted/path symbol: what a definition is named.
fn last_segment(symbol: &str) -> String {
    vecq::refs::segments(symbol)
        .pop()
        .unwrap_or_else(|| symbol.to_string())
}

fn rel(root: &Path, path: &Path) -> String {
    let base = if root.is_file() {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    path.strip_prefix(base)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

/// A parsed file, kept for the second hop.
struct Parsed {
    file: String,
    doc: ParsedDocument,
    content: String,
}

fn definitions_in(parsed: &Parsed, name: &str, out: &mut Vec<Definition>) {
    fn visit(
        elements: &[DocumentElement],
        trail: &mut Vec<String>,
        file: &str,
        name: &str,
        out: &mut Vec<Definition>,
    ) {
        for e in elements {
            if e.name.as_deref() == Some(name) && is_definition(&e.element_type) {
                out.push(Definition {
                    file: file.to_string(),
                    name: name.to_string(),
                    element_type: e.element_type.to_string(),
                    line_start: e.line_start,
                    line_end: e.line_end,
                    signature: e
                        .attributes
                        .get("signature")
                        .and_then(|v| v.as_str())
                        .map(str::to_string)
                        .or_else(|| e.content.lines().next().map(|l| l.trim().to_string())),
                    crumbtrail: (!trail.is_empty()).then(|| trail.join(" > ")),
                    calls: e
                        .scope
                        .as_ref()
                        .map(|s| {
                            let mut names: Vec<String> = Vec::new();
                            for c in &s.calls {
                                if !names.contains(&c.callee) {
                                    names.push(c.callee.clone());
                                }
                            }
                            names
                        })
                        .unwrap_or_default(),
                });
            }
            let named = e.scope.is_some() && e.name.is_some();
            if named {
                trail.push(e.name.clone().unwrap_or_default());
            }
            visit(&e.children, trail, file, name, out);
            if named {
                trail.pop();
            }
        }
    }
    visit(
        &parsed.doc.elements,
        &mut Vec::new(),
        &parsed.file,
        name,
        out,
    );
}

fn references_to(parsed: &Parsed, symbol: &str) -> Vec<TracedCall> {
    references_in(&parsed.doc, symbol)
        .into_iter()
        .map(|r| TracedCall {
            kind: match r.kind {
                vecq::ReferenceKind::Call => "call".to_string(),
                vecq::ReferenceKind::Import => "import".to_string(),
            },
            name: r.name,
            scope: r.scope,
            line: r.line,
            line_end: r.line_end,
            text: parsed.content.get(r.start..r.end).unwrap_or("").to_string(),
        })
        .collect()
}

fn group_by_file(parsed: &[Parsed], symbol: &str) -> Vec<FileReferences> {
    let mut by_file: BTreeMap<String, Vec<TracedCall>> = BTreeMap::new();
    for p in parsed {
        let refs = references_to(p, symbol);
        if !refs.is_empty() {
            by_file.entry(p.file.clone()).or_default().extend(refs);
        }
    }
    by_file
        .into_iter()
        .map(|(file, references)| FileReferences { file, references })
        .collect()
}

/// Pick the definition a callee means, by name and enclosing scope.
///
/// `candidates` are every definition under the path named like the
/// callee's last segment. A callee qualified by a type or module
/// (`Command::new`, `Store.save` — a `::` path, or a capitalised
/// qualifier) keeps only candidates whose crumbtrail names the qualifier
/// (`impl Command`, `class Store`). A receiver call (`cmd.arg`, `self.save`)
/// names a value whose type vecq does not know, so it is treated like a
/// bare call. What is left resolves when it is exactly one definition;
/// several is `ambiguous` (count reported, no definitions listed); none is
/// a callee defined elsewhere.
fn resolve_callee(callee: &str, candidates: Vec<Definition>) -> Callee {
    let count = candidates.len();
    let segments = vecq::refs::segments(callee);
    let qualifier = if segments.len() >= 2 {
        segments[segments.len() - 2].as_str()
    } else {
        ""
    };
    let qualifier_is_a_type = !qualifier.is_empty()
        && !matches!(
            qualifier,
            "self" | "Self" | "super" | "crate" | "this" | "cls"
        )
        && (callee.contains("::")
            || qualifier
                .chars()
                .next()
                .map(|c| c.is_uppercase())
                .unwrap_or(false));
    let narrowed: Vec<Definition> = if qualifier_is_a_type {
        candidates
            .into_iter()
            .filter(|d| {
                d.crumbtrail
                    .as_deref()
                    .map(|trail| trail.split(" > ").any(|part| scope_names(part, qualifier)))
                    .unwrap_or(false)
            })
            .collect()
    } else {
        candidates
    };
    match narrowed.len() {
        1 => Callee {
            name: callee.to_string(),
            language: String::new(),
            definitions: narrowed,
            ambiguous: false,
            candidates: count,
        },
        0 => Callee {
            name: callee.to_string(),
            language: String::new(),
            definitions: Vec::new(),
            ambiguous: false,
            candidates: count,
        },
        n => Callee {
            name: callee.to_string(),
            language: String::new(),
            definitions: Vec::new(),
            ambiguous: true,
            candidates: n,
        },
    }
}

/// Does a crumbtrail part (`impl Command`, `Command`, `class Store`,
/// `impl Display for Command`) name `qualifier`?
fn scope_names(part: &str, qualifier: &str) -> bool {
    part.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word == qualifier)
}

/// The trace, and every path the walk visited (for the `.agentignore`
/// advisories; never part of the result).
pub(super) async fn trace(args: &TraceSymbolArgs) -> (Trace, Vec<std::path::PathBuf>) {
    let (targets, _) = walk(&args.path, args.depth, args.respect_agentignore);
    let walked: Vec<std::path::PathBuf> = targets.iter().map(|(p, _, _)| p.clone()).collect();
    let mut parsed: Vec<Parsed> = Vec::new();
    let mut failed: Vec<FailedFile> = Vec::new();
    let mut files_scanned = 0usize;
    for (path, size, _) in targets {
        let ftype = FileType::from_path(&path);
        if ftype == FileType::Unknown || matches!(ftype, FileType::Text | FileType::Markdown) {
            continue;
        }
        files_scanned += 1;
        let file = rel(&args.path, &path);
        if size > MAX_FILE_BYTES_PUBLIC {
            failed.push(FailedFile {
                file,
                error: "file_too_large".into(),
            });
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(e) => {
                failed.push(FailedFile {
                    file,
                    error: e.to_string(),
                });
                continue;
            }
        };
        match vecq::parse_file(&content, ftype).await {
            Ok(doc) => parsed.push(Parsed { file, doc, content }),
            Err(e) => failed.push(FailedFile {
                file,
                error: e.to_string(),
            }),
        }
    }

    let name = last_segment(&args.name);
    let mut definitions = Vec::new();
    for p in &parsed {
        definitions_in(p, &name, &mut definitions);
    }
    let references = group_by_file(&parsed, &args.name);

    // Callers: the distinct scopes that call the symbol (an import alone does
    // not make a caller); hops = 2 adds who references each of those scopes.
    let mut callers: Vec<Caller> = Vec::new();
    for file in &references {
        for r in file.references.iter().filter(|r| r.kind == "call") {
            let scope = r.scope.join(".");
            if scope == vecq::types::refs::MODULE_SCOPE
                || callers
                    .iter()
                    .any(|c| c.file == file.file && c.scope == scope)
            {
                continue;
            }
            let callers_of = if args.hops >= 2 {
                let last = r.scope.last().cloned().unwrap_or_default();
                group_by_file(&parsed, &last)
            } else {
                Vec::new()
            };
            callers.push(Caller {
                file: file.file.clone(),
                scope,
                callers: callers_of,
            });
        }
    }

    // Callees: what the definition(s) call, resolved to definitions found here.
    let mut callees: Vec<Callee> = Vec::new();
    for def in &definitions {
        // Only the caller's own language can define what it calls: a Rust
        // `alpha()` is never the Python `def alpha`. When the traced symbol
        // is defined in two languages, each definition's callees resolve
        // within its own language and are listed under it.
        let caller_type = FileType::from_path(Path::new(&def.file));
        let language = caller_type.to_string().to_lowercase();
        for callee in &def.calls {
            if callees
                .iter()
                .any(|c| &c.name == callee && c.language == language)
            {
                continue;
            }
            let target = last_segment(callee);
            let mut found = Vec::new();
            for p in parsed
                .iter()
                .filter(|p| FileType::from_path(Path::new(&p.file)) == caller_type)
            {
                definitions_in(p, &target, &mut found);
            }
            let mut resolved = resolve_callee(callee, found);
            resolved.language = language.clone();
            callees.push(resolved);
        }
    }

    let trace = Trace {
        symbol: args.name.clone(),
        definitions,
        references,
        callers,
        callees,
        files_scanned,
        failed,
    };
    (trace, walked)
}
