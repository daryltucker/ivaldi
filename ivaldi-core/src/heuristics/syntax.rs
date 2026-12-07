//! SyntaxGuard: after a write, does the file still parse? tree-sitter never
//! returns `Err`, so a parse "Ok" means nothing — `fn broken( {` parses. The signal is vecq's
//! `metadata.syntax_errors` — named with the first ERROR element's line. Python's parser returns `Err` with a location; that path
//! is kept until vecq moves Python to tree-sitter.

use super::Heuristic;
use crate::advisory::AdvisoryMessage;
use std::path::Path;

/// Validates source file syntax using vecq's parse + error count.
pub struct SyntaxGuard;

/// What the guard learned about one file.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    /// `count` ERROR/MISSING nodes; `first_line` of the first ERROR element.
    Errors {
        count: u64,
        first_line: Option<u64>,
    },
    /// The parser refused the file (Python): its message and the line it
    /// named (vecq's `ParseError.line`; 0 there means unknown).
    Refused {
        message: String,
        line: Option<u64>,
    },
}

/// Parse `content` as `ftype` and judge it. Pure: no I/O, no advisory.
pub fn judge(content: &str, ftype: vecq::FileType) -> Option<Verdict> {
    let parsed = crate::observe::vecq::block_on(async {
        vecq::parse_file(content, ftype)
            .await
            .map(|doc| (doc.metadata.syntax_errors, first_error_line(&doc.elements)))
    })
    .ok()?;
    Some(match parsed {
        Ok((0, _)) => Verdict::Clean,
        Ok((count, first_line)) => Verdict::Errors {
            count: count as u64,
            first_line,
        },
        Err(vecq::VecqError::ParseError { line, message, .. }) => Verdict::Refused {
            message,
            line: (line > 0).then_some(line as u64),
        },
        Err(e) => Verdict::Refused {
            message: e.to_string(),
            line: None,
        },
    })
}

/// Line of the first element vecq marked `attributes.kind == "ERROR"`.
fn first_error_line(elements: &[vecq::DocumentElement]) -> Option<u64> {
    for e in elements {
        if e.attributes
            .get(vecq::types::attr::KIND)
            .and_then(|v| v.as_str())
            == Some("ERROR")
        {
            return Some(e.line_start as u64);
        }
        if let Some(line) = first_error_line(&e.children) {
            return Some(line);
        }
    }
    None
}

impl Heuristic for SyntaxGuard {
    fn id(&self) -> &'static str {
        "syntax_guard"
    }
    fn description(&self) -> &'static str {
        "Validates source file syntax using vecq parser"
    }

    fn check_post(
        &self,
        path: &Path,
        _op: &str,
        _error: Option<&crate::response::ErrorDetail>,
    ) -> Option<AdvisoryMessage> {
        let ftype = vecq::FileType::from_path(path);
        // Prose has no syntax; unsupported types have no parser.
        if !ftype.is_supported() || matches!(ftype, vecq::FileType::Text | vecq::FileType::Markdown)
        {
            return None;
        }
        // Heuristics are opinions, never gates: unreadable file or runtime
        // trouble → stay silent rather than poison the op.
        let content = std::fs::read_to_string(path).ok()?;
        let verdict = judge(&content, ftype)?;

        let lang_label = format!("{:?}", ftype).to_lowercase();
        let helper_cmd = match ftype {
            vecq::FileType::Rust => "`cargo check`",
            vecq::FileType::Python => "`python -m py_compile <file>`",
            vecq::FileType::Go => "`go build`",
            _ => "an appropriate compiler or linter",
        };
        let clean = verdict == Verdict::Clean;
        let payload = match verdict {
            Verdict::Clean => serde_json::json!({
                "syntax_valid": true,
                "language": lang_label,
                "syntax_errors": 0,
                "instrumentation": format!("Target file type: {}. vecq parsed the file with 0 syntax errors.", lang_label)
            }),
            Verdict::Errors { count, first_line } => serde_json::json!({
                "syntax_valid": false,
                "language": lang_label,
                "syntax_errors": count,
                "first_error_line": first_line,
                "instrumentation": format!(
                    "Target file type: {}. vecq found {} syntax error(s){}. Review that region or use {}.",
                    lang_label, count,
                    first_line.map(|l| format!(", the first at line {}", l)).unwrap_or_default(),
                    helper_cmd
                )
            }),
            Verdict::Refused { message, line } => serde_json::json!({
                "syntax_valid": false,
                "language": lang_label,
                "first_error_line": line,
                "instrumentation": format!(
                    "Target file type: {}. The parser refused the file{}: {}. Review that region or use {}.",
                    lang_label,
                    line.map(|l| format!(" at line {}", l)).unwrap_or_default(),
                    message,
                    helper_cmd
                )
            }),
        };
        // A file the write just broke is a Warning: the agent must act on it.
        Some(if clean {
            AdvisoryMessage::tool_info(payload)
        } else {
            AdvisoryMessage::tool_warn(payload)
        })
    }
}

impl SyntaxGuard {
    pub fn apply(path: &Path) -> Option<AdvisoryMessage> {
        Self.check_post(path, "write", None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vecq::FileType;

    #[test]
    fn broken_rust_is_not_valid() {
        assert_eq!(
            judge("fn broken( {\n", FileType::Rust),
            Some(Verdict::Errors {
                count: 1,
                first_line: Some(1)
            })
        );
    }

    #[test]
    fn clean_rust_is_valid() {
        assert_eq!(judge("fn ok() {}\n", FileType::Rust), Some(Verdict::Clean));
    }

    #[test]
    fn python_syntax_error_is_refused_with_a_location() {
        match judge("def broken(:\n    pass\n", FileType::Python) {
            Some(Verdict::Refused { line, .. }) => assert_eq!(line, Some(1)),
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn advisory_names_the_count_and_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.rs");
        std::fs::write(&path, "fn ok() {}\nfn broken( {\n").unwrap();
        let adv = SyntaxGuard::apply(&path).expect("advisory");
        let text = adv.content.to_string();
        assert!(text.contains("\"syntax_valid\":false"), "{text}");
        assert!(text.contains("\"first_error_line\":2"), "{text}");
        assert_eq!(adv.level, crate::advisory::AdvisoryLevel::Warn);
    }

    /// Python's parser refuses rather than counting ERROR nodes; the line it
    /// names is the same `first_error_line` every other language reports.
    #[test]
    fn python_advisory_names_the_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.py");
        std::fs::write(&path, "def ok():\n    pass\ndef broken(:\n    pass\n").unwrap();
        let adv = SyntaxGuard::apply(&path).expect("advisory");
        let text = adv.content.to_string();
        assert!(text.contains("\"syntax_valid\":false"), "{text}");
        assert!(text.contains("\"first_error_line\":3"), "{text}");
        assert_eq!(adv.level, crate::advisory::AdvisoryLevel::Warn);
    }

    #[test]
    fn a_clean_file_is_info() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ok.rs");
        std::fs::write(&path, "fn ok() {}\n").unwrap();
        let adv = SyntaxGuard::apply(&path).expect("advisory");
        assert_eq!(adv.level, crate::advisory::AdvisoryLevel::Info);
    }
}
