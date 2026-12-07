//! The result shape of trace_symbol.

use serde::{Deserialize, Serialize};

/// Where a symbol is defined.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Definition {
    pub file: String,
    pub name: String,
    pub element_type: String,
    pub line_start: usize,
    pub line_end: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Enclosing element (`impl S`, `class K`), when nested
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crumbtrail: Option<String>,
    /// Callee names of this definition, in order (vecq's `calls[]`)
    pub calls: Vec<String>,
}

/// One reference: a call or an import, with the text as written.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TracedCall {
    /// "call" or "import"
    pub kind: String,
    /// What matched, as written (`crate::a::alpha`, `self.alpha`)
    pub name: String,
    /// Enclosing scopes, outermost first; `["<module>"]` at module level
    pub scope: Vec<String>,
    pub line: usize,
    pub line_end: usize,
    /// The call expression or import statement, as written
    pub text: String,
}

/// References grouped by file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileReferences {
    pub file: String,
    pub references: Vec<TracedCall>,
}

/// A caller found one hop out: the scope that references the symbol, and
/// (hops = 2) who references that scope.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Caller {
    pub file: String,
    /// The enclosing scope's name (`beta`, `Store.save`)
    pub scope: String,
    /// hops = 2: references to this caller, grouped by file
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callers: Vec<FileReferences>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailedFile {
    pub file: String,
    pub error: String,
}

/// The result of trace_symbol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Trace {
    pub symbol: String,
    pub definitions: Vec<Definition>,
    pub references: Vec<FileReferences>,
    /// Scopes that reference the symbol (one hop); with `hops: 2` each
    /// carries its own callers.
    pub callers: Vec<Caller>,
    /// Names the definition calls, each resolved to definitions found under
    /// the path (empty when not found there).
    pub callees: Vec<Callee>,
    pub files_scanned: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<FailedFile>,
}

/// A name the definition calls, resolved to the definition it most
/// plausibly means. vecq has no type information, so resolution is by
/// name and enclosing scope: `Command::new` resolves only to a `new`
/// whose crumbtrail names `Command`; a bare or receiver call (`helper()`,
/// `cmd.arg(..)`) resolves only when exactly one definition carries the
/// name. Anything else is `ambiguous` with the candidate count and no
/// definitions — a list of every same-named stranger was worse than none (`Command::new` would otherwise list every unrelated `new`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Callee {
    pub name: String,
    /// The calling definition's language (`rust`, `python`); candidates
    /// come from that language only.
    #[serde(default)]
    pub language: String,
    pub definitions: Vec<Definition>,
    /// Several definitions could be meant and nothing in the call picks one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous: bool,
    /// How many definitions under the path carry the name (0 when the
    /// callee is defined elsewhere — a dependency or the standard library).
    #[serde(default)]
    pub candidates: usize,
}

impl Trace {
    pub fn reference_count(&self) -> usize {
        self.references.iter().map(|f| f.references.len()).sum()
    }

    /// Page the flat reference list; returns whether anything was cut.
    pub fn paginate(&mut self, offset: usize, cap: usize) -> bool {
        let mut skip = offset;
        let mut keep = if cap == 0 { usize::MAX } else { cap };
        let mut truncated = false;
        for file in &mut self.references {
            let mut kept = Vec::new();
            for r in file.references.drain(..) {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                if keep == 0 {
                    truncated = true;
                    continue;
                }
                keep -= 1;
                kept.push(r);
            }
            file.references = kept;
        }
        self.references.retain(|f| !f.references.is_empty());
        truncated
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pagination_cuts_across_files() {
        let mut t = Trace {
            symbol: "a".into(),
            definitions: vec![],
            references: vec![
                FileReferences {
                    file: "a.rs".into(),
                    references: vec![call(1), call(2)],
                },
                FileReferences {
                    file: "b.rs".into(),
                    references: vec![call(3)],
                },
            ],
            callers: vec![],
            callees: vec![],
            files_scanned: 2,
            failed: vec![],
        };
        assert!(t.paginate(1, 1));
        assert_eq!(t.reference_count(), 1);
        assert_eq!(t.references[0].references[0].line, 2);
    }

    fn call(line: usize) -> TracedCall {
        TracedCall {
            kind: "call".into(),
            name: "a".into(),
            scope: vec!["f".into()],
            line,
            line_end: line,
            text: "a()".into(),
        }
    }
}
