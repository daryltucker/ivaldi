//! # Protected regions — string literals and comment trivia survive a rename
//!
//! ## PURPOSE
//! The masked replace every rename uses: `old` → `new` only outside the
//! byte ranges vecq says are string literals or element trivia, and only on
//! identifier word boundaries. One mechanism for every scope.
//!
//! ## PROTECTED REGIONS (string literals are never corrupted)
//! A blind `content.replace(old, new)` rewrites string literals too —
//! renaming `helper` used to turn `"helper in body string"` into
//! `"helper_v2 in body string"`. The replace therefore runs only OUTSIDE a
//! protected-region map built from the very JSON `parse_with_spans`
//! already produces:
//! - every `strings[].start/end` across the element tree AND `module`
//!   (ivaldi's `walk_elements` skips `module`, so module strings are picked
//!   up by an explicit recursive walk); the offsets cover the ENTIRE literal
//!   including delimiters;
//! - every element's trivia byte range via `ElementSpan::leading_start()` /
//!   `trailing_end()` — the only place top-level and between-children
//!   comments live, since comments are never span nodes.
//!
//! Overlapping ranges are merged, and every candidate match additionally
//! passes a word-boundary check, so renaming `get` never touches `getter`.
//!
//! Only `start`/`end` byte offsets are consumed — never `value`: Python
//! string values are escape-decoded, so `value.len()` does not match the
//! source length. Spans are consumed before any `strip_positions` could run.
//!
//! ### Known limitations (accepted, documented)
//! - In-body comments are NOT protected: vecq exposes neither spans nor
//!   trivia for them, so a rename inside one is rewritten. The one hole.
//! - Folded strings (C `"a" "b"`, Python implicit concat, `+`-chains) span
//!   the whole expression including identifiers, so a rename inside one may
//!   be skipped — a missed rename, never corruption.
//! - Interpolation holes (`f"{x}"`, `` `${x}` ``, `"$s"`) are protected with
//!   the literal; renaming the hole variable will not update it (potential
//!   NameError, never corruption). Rust format strings have no holes.
//! - Char literals (`'h'`) are not string nodes, so they stay unprotected;
//!   only very short `old_name` values bite, and the word-boundary guard
//!   does not save `'h'`.
//! - Data formats (JSON/TOML/YAML/HTML/Markdown) carry no `strings[]` at
//!   all, so they get no protection; the key/value rename edge case remains.
//! - Unsupported file types (FileType::Text/Unknown, incl. `.ts` — no
//!   parser exists) get the word-boundary guard only; see the
//!   `hammer_fallback` advisory.

use crate::observe::vecq::{span_of, walk_elements};

/// Collect the byte regions of the file a rename must never rewrite:
/// every string literal (element tree AND module) plus every element's
/// trivia range — the only place top-level and between-children comments
/// live. Returned sorted and merged so the mask test is a plain overlap
/// check. Only `start`/`end` byte offsets are read, never `value` (Python
/// values are escape-decoded; their length does not match the source).
pub(super) fn collect_protected_regions(doc: &serde_json::Value) -> Vec<(usize, usize)> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    // Recursive walk, not `walk_elements`: this also picks up
    // `module.strings`, which `walk_elements` skips (module is a
    // NON_ELEMENT_KEY). Module-level literals (e.g. a Rust `const` at the
    // top of a file) live exactly there.
    collect_string_spans(doc, &mut ranges);
    // Trivia per element. `walk_elements` visits every element once; the
    // dedup it does is harmless here (same span → same trivia). Module
    // carries no `source`, so skipping it loses nothing.
    walk_elements(doc, |_key, element| {
        if let Some(span) = span_of(element) {
            let lead = span.leading_start();
            if lead < span.start {
                ranges.push((lead, span.start));
            }
            let trail = span.trailing_end();
            if span.end < trail {
                ranges.push((span.end, trail));
            }
        }
    });
    merge_ranges(ranges)
}

/// Recursively gather every `strings[]` entry that carries `start`/`end`
/// byte offsets. The offsets cover the ENTIRE literal including delimiters
/// (verified against vecq v1.2.0 for Rust/Python/JS/Go/Bash/C/C++/CUDA);
/// interpolation holes are inside the span, so they are protected too.
/// Entries without offsets (e.g. `calls[].args[]`) are skipped — the same
/// literal always appears in `strings[]` with offsets.
fn collect_string_spans(value: &serde_json::Value, out: &mut Vec<(usize, usize)>) {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(strings) = map.get("strings").and_then(|v| v.as_array()) {
                for s in strings {
                    if let (Some(start), Some(end)) = (
                        s.get("start").and_then(|v| v.as_u64()),
                        s.get("end").and_then(|v| v.as_u64()),
                    ) && end >= start
                    {
                        out.push((start as usize, end as usize));
                    }
                }
            }
            for v in map.values() {
                collect_string_spans(v, out);
            }
        }
        serde_json::Value::Array(items) => {
            for v in items {
                collect_string_spans(v, out);
            }
        }
        _ => {}
    }
}

/// Sort and merge overlapping/adjacent ranges. Merging preserves the exact
/// union of protected bytes, so it changes nothing semantically — it only
/// keeps the list small.
fn merge_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// Replace `old` with `new` only OUTSIDE `protected` regions, and only
/// where the match sits on identifier word boundaries (renaming `get` must
/// not touch `getter`). Returns the new text and the number of sites
/// rewritten. `protected` must be sorted and merged (`merge_ranges`).
/// Every match position comes from `match_indices`, which only ever yields
/// char boundaries, so the slices below cannot panic.
pub(super) fn replace_outside_masked(
    content: &str,
    old: &str,
    new: &str,
    protected: &[(usize, usize)],
) -> (String, usize) {
    if old.is_empty() || old == new {
        return (content.to_string(), 0);
    }
    let mut edits: Vec<(usize, usize)> = Vec::new();
    for (pos, _) in content.match_indices(old) {
        let end = pos + old.len();
        // Overlap with a protected region → those bytes belong to a string
        // literal or comment trivia; leave them exactly as they are. A match
        // that merely touches a region boundary (pos == q or end == p) is
        // still outside it and may be replaced.
        if protected.iter().any(|&(p, q)| pos < q && p < end) {
            continue;
        }
        // Word-boundary guard: a hit inside a longer identifier is a
        // different symbol.
        if !word_boundary(content, pos, end) {
            continue;
        }
        edits.push((pos, end));
    }
    if edits.is_empty() {
        return (content.to_string(), 0);
    }
    let sites = edits.len();
    // Splice on the ORIGINAL content (matches never re-scan the replacement,
    // so `old` → `new` where new contains old cannot cascade).
    let mut out = String::with_capacity(content.len());
    let mut cursor = 0;
    for (start, end) in edits {
        out.push_str(&content[cursor..start]);
        out.push_str(new);
        cursor = end;
    }
    out.push_str(&content[cursor..]);
    (out, sites)
}

/// Identifier characters for the boundary check: Unicode alphanumerics plus
/// `_` (every supported language) and `$` (JavaScript identifiers).
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// True when neither neighbour of `content[start..end]` is an identifier
/// character — i.e. the match is a whole symbol, not a fragment of one.
fn word_boundary(content: &str, start: usize, end: usize) -> bool {
    let prev_ok = content[..start]
        .chars()
        .next_back()
        .is_none_or(|c| !is_ident_char(c));
    let next_ok = content[end..]
        .chars()
        .next()
        .is_none_or(|c| !is_ident_char(c));
    prev_ok && next_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masked_replace_skips_protected_regions_and_longer_identifiers() {
        // String literal at bytes 19..30, `getter` at 33..39, code sites at
        // 3..6 and 52..55. Only the code sites may change.
        let content = "fn get(x) { return \"get value\" + getter; }\nlet y = get(1);";
        let protected = [(19, 30)];
        let (out, sites) = replace_outside_masked(content, "get", "fetch", &protected);
        assert_eq!(sites, 2);
        assert!(
            out.contains("\"get value\""),
            "string literal rewritten: {out}"
        );
        assert!(out.contains("getter"), "longer identifier rewritten: {out}");
        assert!(out.contains("fn fetch(x)"), "code site missed: {out}");
        assert!(out.contains("fetch(1)"), "code site missed: {out}");
        assert!(!out.contains("fetch value"), "string content leaked: {out}");
    }

    #[test]
    fn masked_replace_is_a_noop_without_matches_or_when_old_eq_new() {
        let content = "fn alpha() {}";
        assert_eq!(
            replace_outside_masked(content, "beta", "gamma", &[]),
            (content.to_string(), 0)
        );
        assert_eq!(
            replace_outside_masked(content, "alpha", "alpha", &[]),
            (content.to_string(), 0)
        );
        assert_eq!(
            replace_outside_masked(content, "", "x", &[]),
            (content.to_string(), 0)
        );
    }

    #[test]
    fn merge_ranges_unions_overlapping_and_adjacent() {
        let merged = merge_ranges(vec![(10, 20), (0, 5), (5, 8), (15, 30)]);
        assert_eq!(merged, vec![(0, 8), (10, 30)]);
    }
}
