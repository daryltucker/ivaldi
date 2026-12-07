//! Byte-span resolution for `edit_file --query`: the selector resolved to the
//! element's exact bytes, lines and column derived from those bytes by ivaldi's
//! own index, and the delete rule.
//!
//! No indentation healing and no anchor trimming here: the agent writes the
//! element exactly as `read_file --query` returned it (symmetric read/write).

use super::ResolvedEdit;
use crate::observe::vecq::ElementSpan;

/// Byte offset where each 1-indexed line starts.
pub struct LineIndex {
    starts: Vec<usize>,
}

impl LineIndex {
    pub fn new(content: &str) -> Self {
        let mut starts = vec![0usize];
        for (i, b) in content.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self { starts }
    }

    /// 1-indexed line containing `byte` (a byte at EOF lands on the last line).
    pub fn line_of(&self, byte: usize) -> usize {
        match self.starts.binary_search(&byte) {
            Ok(i) => i + 1,
            Err(i) => i,
        }
    }

    /// 1-indexed column (in bytes) of `byte` within its line.
    pub fn column_of(&self, byte: usize) -> usize {
        let line = self.line_of(byte);
        byte - self.starts[line - 1] + 1
    }
}

/// The file's newline convention, detected from its first line ending.
pub fn newline_style(content: &str) -> &'static str {
    match content.find('\n') {
        Some(i) if i > 0 && content.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

/// Resolve an element span to the splice `apply_edits` executes.
pub fn resolve_span(
    content: &str,
    span: &ElementSpan,
    replacement: &str,
    site: String,
) -> ResolvedEdit {
    let index = LineIndex::new(content);
    let mut heuristics_triggered = Vec::new();
    let (start_byte, end_byte, replacement_text) = if replacement.trim().is_empty() {
        let (s, e) = delete_range(content, span);
        (s, e, String::new())
    } else {
        let mut text = adopt(content, replacement);
        if let Some(sep) = duplicated_separator(&text, &span.trailing) {
            text.truncate(text.len() - sep.len_utf8());
            heuristics_triggered.push("separator_trimming".to_string());
        }
        (span.start, span.end, text)
    };
    let last = if span.end > span.start {
        span.end - 1
    } else {
        span.start
    };
    let indent_mismatch = indent_mismatch(content, span, &replacement_text);
    ResolvedEdit {
        start_byte,
        end_byte,
        replacement_text,
        heuristics_triggered,
        start_line: index.line_of(span.start),
        end_line: index.line_of(last),
        column_start: index.column_of(span.start),
        site: Some(site),
        selector_kind: "query",
        indent_mismatch,
    }
}

/// Insight, never an adjustment: a replacement for an element that sits
/// after an indent (a method, a nested block) whose continuation lines are
/// indented LESS than the element's own continuation lines — or, for a
/// one-line element, less than the element's own indent. The symmetric read
/// (first line bare, the rest as in the file) never trips it; a naked
/// (indent-0) body does, in Rust (closing brace at 0) and in Python (body at
/// the `def`'s indent). The edit is written as sent either way.
fn indent_mismatch(
    content: &str,
    span: &ElementSpan,
    replacement: &str,
) -> Option<super::IndentMismatch> {
    let line_start = content[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &content[line_start..span.start];
    if prefix.is_empty() || !prefix.chars().all(|c| c == ' ' || c == '\t') {
        return None; // top level, or the element starts mid-line
    }
    let min_indent = |text: &str| {
        text.lines()
            .skip(1)
            .filter(|l| !l.trim().is_empty())
            .map(|l| l.len() - l.trim_start().len())
            .min()
    };
    let found = min_indent(replacement)?;
    let expected = min_indent(&content[span.start..span.end]).unwrap_or(prefix.len());
    (found < expected).then_some(super::IndentMismatch { expected, found })
}

/// Replacement text in the file's newline style, minus one trailing newline:
/// an element's span never includes its own line ending (its trailing trivia
/// does), so a replacement that ends in one would leave a blank line behind.
fn adopt(content: &str, replacement: &str) -> String {
    let nl = newline_style(content);
    let trimmed = replacement
        .strip_suffix("\r\n")
        .or_else(|| replacement.strip_suffix('\n'))
        .unwrap_or(replacement);
    if nl == "\r\n" {
        trimmed.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        trimmed.replace("\r\n", "\n")
    }
}

/// Separators (`,` `;`) after an element are its trailing trivia, not its
/// span. An agent that copies the line including the separator would
/// duplicate it; like anchor trimming, drop the copy and say so.
fn duplicated_separator(replacement: &str, trailing: &str) -> Option<char> {
    let sep = trailing.chars().next().filter(|c| matches!(c, ',' | ';'))?;
    replacement.ends_with(sep).then_some(sep)
}

/// Delete rule: an empty replacement removes the element, the leading
/// trivia it owns (blank lines, the doc comment that describes it) and its
/// trailing trivia through the end of its line, so no orphaned comment or
/// blank line remains. Trivia lines that are pure punctuation (a JSON root
/// bracket, a separator on its own line) are structure, not description —
/// they stay.
pub fn delete_range(content: &str, span: &ElementSpan) -> (usize, usize) {
    let bytes = content.as_bytes();
    let leading = consumed_leading(&span.leading);
    let trailing = consumed_trailing(&span.trailing);
    let mut start = span.start - leading.len();
    let mut end = span.end + trailing.len();

    if !trailing.contains('\n') {
        // The element's line ending belongs to someone else (a Markdown list
        // frame, a class body): take it only when content follows, so a file
        // never loses its final newline.
        let rest = &bytes[end..];
        if rest.starts_with(b"\r\n") && rest.len() > 2 {
            end += 2;
        } else if rest.starts_with(b"\n") && rest.len() > 1 {
            end += 1;
        } else if !leading.contains('\n') {
            if bytes[..start].ends_with(b"\r\n") {
                start -= 2;
            } else if bytes[..start].ends_with(b"\n") {
                start -= 1;
            }
        }
    }
    // A file never starts with a blank line.
    if start == 0 {
        let rest = &bytes[end..];
        if rest.starts_with(b"\r\n") {
            end += 2;
        } else if rest.starts_with(b"\n") {
            end += 1;
        }
    }
    (start, end)
}

/// The suffix of the leading trivia after its last structural line.
fn consumed_leading(leading: &str) -> &str {
    let mut cut = 0usize;
    let mut pos = 0usize;
    for line in leading.split_inclusive('\n') {
        pos += line.len();
        if is_structural(line) {
            cut = pos;
        }
    }
    &leading[cut..]
}

/// The trailing trivia through its first newline (all of it when none).
fn consumed_trailing(trailing: &str) -> &str {
    match trailing.find('\n') {
        Some(i) => &trailing[..=i],
        None => trailing,
    }
}

/// A line that carries punctuation but no letters or digits: `{`, `},`, `[`.
fn is_structural(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.chars().any(|c| c.is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: usize, end: usize, leading: &str, trailing: &str) -> ElementSpan {
        ElementSpan {
            start,
            end,
            leading: leading.into(),
            trailing: trailing.into(),
        }
    }

    fn deleted(content: &str, s: &ElementSpan) -> String {
        let (a, b) = delete_range(content, s);
        format!("{}{}", &content[..a], &content[b..])
    }

    #[test]
    fn line_index_maps_bytes_to_lines_and_columns() {
        let idx = LineIndex::new("ab\ncd\n");
        assert_eq!(idx.line_of(0), 1);
        assert_eq!(idx.line_of(3), 2);
        assert_eq!(idx.line_of(6), 3);
        assert_eq!(idx.column_of(4), 2);
    }

    #[test]
    fn delete_consumes_doc_comment_and_blank_line_before_a_function() {
        let src = "fn alpha() {\n    1\n}\n\n/// doc for beta\npub fn beta() -> u32 {\n    2\n}\n";
        let beta = span(39, 69, "\n/// doc for beta\n", "\n");
        assert_eq!(deleted(src, &beta), "fn alpha() {\n    1\n}\n");
    }

    #[test]
    fn delete_of_first_function_never_leaves_a_blank_first_line() {
        let src = "fn alpha() {\n    1\n}\n\n/// doc for beta\npub fn beta() -> u32 {\n    2\n}\n";
        let alpha = span(0, 20, "", "\n");
        assert_eq!(
            deleted(src, &alpha),
            "/// doc for beta\npub fn beta() -> u32 {\n    2\n}\n"
        );
    }

    #[test]
    fn delete_of_a_method_takes_its_indented_doc_comment() {
        let src = "struct S;\nimpl S {\n    /// doc m\n    pub fn m(&self) -> u8 { 1 }\n}\n";
        let m = span(37, 64, "    /// doc m\n    ", "\n");
        assert_eq!(deleted(src, &m), "struct S;\nimpl S {\n}\n");
    }

    #[test]
    fn delete_keeps_a_json_root_bracket_that_rides_in_trivia() {
        let src = "{\n  \"a\": 1,\n  \"b\": {\"c\": 2}\n}\n";
        let a = span(4, 10, "{\n  ", ",\n");
        assert_eq!(deleted(src, &a), "{\n  \"b\": {\"c\": 2}\n}\n");
        let b = span(14, 27, "  ", "\n}\n");
        assert_eq!(deleted(src, &b), "{\n  \"a\": 1,\n}\n");
    }

    #[test]
    fn delete_of_a_list_item_takes_the_frames_newline_but_not_the_files_last() {
        let src = "# T\n\n- [ ] first\n- [x] second\n\nAfter.\n";
        let first = span(5, 16, "", "");
        assert_eq!(deleted(src, &first), "# T\n\n- [x] second\n\nAfter.\n");
        let second = span(17, 29, "", "");
        assert_eq!(deleted(src, &second), "# T\n\n- [ ] first\n\nAfter.\n");
        let last_line = "a\n- x";
        let item = span(2, 5, "", "");
        assert_eq!(deleted(last_line, &item), "a");
    }

    #[test]
    fn delete_of_a_paragraph_leaves_one_blank_line_between_neighbours() {
        let src = "# Title\n\nIntro paragraph.\n\n## Tasks\n";
        let para = span(9, 25, "\n", "\n");
        assert_eq!(deleted(src, &para), "# Title\n\n## Tasks\n");
    }

    #[test]
    fn delete_takes_a_same_line_terminator() {
        let src = "int f(void);\n\nstruct S {\n    int a;\n};\nint g;\n";
        let s = span(14, 37, "\n", ";\n");
        assert_eq!(deleted(src, &s), "int f(void);\nint g;\n");
    }

    #[test]
    fn replace_splices_bytes_only_and_strips_one_trailing_newline() {
        let src = "impl S {\n    pub fn m(&self) -> u8 { 1 }\n}\n";
        let m = span(13, 40, "    ", "\n");
        let r = resolve_span(
            src,
            &m,
            "pub fn m(&self) -> u8 {\n        2\n    }\n",
            "m".into(),
        );
        assert_eq!((r.start_byte, r.end_byte), (13, 40));
        assert_eq!(
            r.replacement_text,
            "pub fn m(&self) -> u8 {\n        2\n    }"
        );
        assert_eq!((r.start_line, r.end_line, r.column_start), (2, 2, 5));
        assert!(r.heuristics_triggered.is_empty());
    }

    #[test]
    fn replace_trims_a_separator_the_trivia_already_owns() {
        let src = "{\n  \"a\": 1,\n  \"b\": 2\n}\n";
        let a = span(4, 10, "{\n  ", ",\n");
        let r = resolve_span(src, &a, "\"a\": 10,", "a".into());
        assert_eq!(r.replacement_text, "\"a\": 10");
        assert_eq!(r.heuristics_triggered, vec!["separator_trimming"]);
        let r = resolve_span(src, &a, "\"a\": 10", "a".into());
        assert!(r.heuristics_triggered.is_empty());
    }

    #[test]
    fn replace_adopts_crlf() {
        let src = "fn a() {}\r\nfn b() {}\r\n";
        let a = span(0, 9, "", "\r\n");
        let r = resolve_span(src, &a, "fn a() {\n    1\n}", "a".into());
        assert_eq!(r.replacement_text, "fn a() {\r\n    1\r\n}");
    }
}
