//! # vecq boundary — the one place ivaldi parses a file into element JSON
//!
//! ## PURPOSE
//! Every parse site (edit, rename, read --query, search, analyze, slice,
//! checkbox, append_to_section, trace) goes through `parse_with_spans`, so
//! every element ivaldi sees carries its byte span (`source`, vecq: every
//! element carries its byte span). There is no second call path without spans.
//!
//! ## KEY TYPES
//! - `ElementSpan` — an element's byte span + the trivia it owns
//! - `span_of` — read `source` from an element object (None = loud refusal
//!   upstream, never a line fallback)
//! - `strip_positions` — remove every byte offset before JSON reaches an
//!   agent (agents never see or send offsets)
//!
//! ## PHILOSOPHY
//! Positions are ivaldi's, not the agent's. Spans drive the splice; lines and
//! columns are derived from the bytes by ivaldi's own `LineIndex` so the
//! response can never disagree with what was written.

mod elements;

pub use elements::{element_label, walk_elements};

use serde_json::Value;
use vecq::{FileType, VecqResult, convert_to_json_with_source, parse_file_with_options};

/// An element's byte span in the file it was parsed from, plus the trivia
/// (blank lines, doc comments, separators) vecq says it owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementSpan {
    /// Byte offset of the first byte of the element's text.
    pub start: usize,
    /// Exclusive byte offset one past the last byte.
    pub end: usize,
    /// Trivia immediately before `start` that belongs to the element.
    pub leading: String,
    /// Trivia immediately after `end` that belongs to the element.
    pub trailing: String,
}

impl ElementSpan {
    /// Byte offset where the owned leading trivia begins.
    pub fn leading_start(&self) -> usize {
        self.start.saturating_sub(self.leading.len())
    }
    /// Exclusive byte offset where the owned trailing trivia ends.
    pub fn trailing_end(&self) -> usize {
        self.end + self.trailing.len()
    }
}

/// Parse `content` as `file_type` and convert to element JSON WITH source
/// spans on every element (vecq `--source-info` semantics).
pub async fn parse_with_spans(content: &str, file_type: FileType) -> VecqResult<Value> {
    parse_with_spans_opts(content, file_type, false).await
}

/// `parse_with_spans` with vecq's usage detection toggled (analyze/slice).
pub async fn parse_with_spans_opts(
    content: &str,
    file_type: FileType,
    enable_usages: bool,
) -> VecqResult<Value> {
    let parsed = parse_file_with_options(content, file_type, enable_usages).await?;
    convert_to_json_with_source(parsed)
}

/// Blocking form for synchronous call sites (read_file, analyze, SyntaxGuard).
pub fn parse_with_spans_blocking(content: &str, file_type: FileType) -> Result<Value, String> {
    block_on(parse_with_spans(content, file_type)).and_then(|r| r.map_err(|e| e.to_string()))
}

/// Run a vecq future from synchronous code, whatever the caller's context:
/// a plain thread, a current-thread test runtime, or the server's
/// multi-thread runtime. The future runs on a dedicated OS thread with its own
/// runtime, so it never nests `block_on` and never needs `block_in_place`
/// (which panics on a current-thread runtime).
pub fn block_on<F>(fut: F) -> Result<F::Output, String>
where
    F: std::future::Future + Send,
    F::Output: Send,
{
    std::thread::scope(|s| {
        s.spawn(|| {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| e.to_string())?;
            Ok(rt.block_on(fut))
        })
        .join()
        .map_err(|_| "vecq parse thread panicked".to_string())?
    })
}

/// The span vecq attached to an element object, if any.
pub fn span_of(element: &Value) -> Option<ElementSpan> {
    let source = element.get("source")?;
    let start = source.get("start")?.as_u64()? as usize;
    let end = source.get("end")?.as_u64()? as usize;
    if end < start {
        return None;
    }
    let text = |k: &str| {
        source
            .get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string()
    };
    Some(ElementSpan {
        start,
        end,
        leading: text("leading"),
        trailing: text("trailing"),
    })
}

/// The element's text as the bytes of the file say it — never `content`
/// re-serialised, never a line splice.
pub fn span_text<'a>(content: &'a str, span: &ElementSpan) -> Option<&'a str> {
    content.get(span.start..span.end)
}

/// Remove every byte offset from a JSON tree before it reaches an agent:
/// the `source` object on elements, and `start`/`end` on calls, strings and
/// references (objects that also carry a `line`). Lines stay — they are for
/// the human reading along.
pub fn strip_positions(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("source");
            if map.contains_key("line") {
                map.remove("start");
                map.remove("end");
            }
            for v in map.values_mut() {
                strip_positions(v);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip_positions),
        _ => {}
    }
}

/// Callee names of a scope-bearing element (`calls[].callee`), in order,
/// deduplicated — what an agent needs to hop to the next symbol.
pub fn callee_names(element: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Some(calls) = element.get("calls").and_then(|v| v.as_array()) {
        for call in calls {
            if let Some(callee) = call.get("callee").and_then(|v| v.as_str())
                && !names.iter().any(|n| n == callee)
            {
                names.push(callee.to_string());
            }
        }
    }
    names
}

/// Locate-shape for friendly search results: every `calls` array becomes its
/// callee names and `strings` is dropped, at every depth (a class carries its
/// methods as children). The full call objects stay one power-mode query away
/// (`.functions[] | .calls`).
pub fn compact_calls(value: &mut Value) {
    match value {
        Value::Object(map) => {
            if map.get("calls").is_some_and(Value::is_array) {
                let names = callee_names(&Value::Object(map.clone()));
                map.insert("calls".into(), serde_json::json!(names));
            }
            map.remove("strings");
            for (key, v) in map.iter_mut() {
                if key != "calls" {
                    compact_calls(v);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(compact_calls),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_element_carries_a_span_that_reproduces_its_content() {
        let src = "fn alpha() {\n    1\n}\n\n/// doc for beta\npub fn beta() -> u32 {\n    2\n}\n";
        let json = parse_with_spans(src, FileType::Rust).await.unwrap();
        let fns = json["functions"].as_array().unwrap();
        assert_eq!(fns.len(), 2);
        let beta = span_of(&fns[1]).expect("beta has a span");
        assert_eq!(
            span_text(src, &beta),
            Some("pub fn beta() -> u32 {\n    2\n}")
        );
        assert_eq!(beta.leading, "\n/// doc for beta\n");
        assert_eq!(fns[1]["content"].as_str(), span_text(src, &beta));
    }

    #[test]
    fn strip_positions_removes_source_and_call_offsets_but_keeps_lines() {
        let mut v = serde_json::json!({
            "functions": [{
                "name": "f", "line_start": 1, "line_end": 2,
                "source": {"start": 0, "end": 10},
                "calls": [{"callee": "g", "line": 2, "line_end": 2, "start": 4, "end": 7}]
            }]
        });
        strip_positions(&mut v);
        let f = &v["functions"][0];
        assert!(f.get("source").is_none());
        assert_eq!(f["line_start"], 1);
        let call = &f["calls"][0];
        assert!(call.get("start").is_none() && call.get("end").is_none());
        assert_eq!(call["line"], 2);
    }

    #[test]
    fn span_of_refuses_an_inverted_span() {
        let v = serde_json::json!({"source": {"start": 5, "end": 2}});
        assert!(span_of(&v).is_none());
    }

    #[test]
    fn callee_names_are_deduplicated_in_order() {
        let v = serde_json::json!({"calls": [
            {"callee": "b"}, {"callee": "a"}, {"callee": "b"}
        ]});
        assert_eq!(callee_names(&v), vec!["b", "a"]);
    }
}
