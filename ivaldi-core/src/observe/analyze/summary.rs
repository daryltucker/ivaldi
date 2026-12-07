//! Shared AST-summary projection: one vecq JSON document in, AstSummary
//! out. Used by analyze_dir, analyze_file, and the slice lenses.

use super::AstSummary;
use crate::observe::vecq::{parse_with_spans_opts, walk_elements};
use std::path::Path;
use vecq::FileType;

/// Keys vecq uses for variable-like elements across languages.
pub(crate) const VARIABLE_KEYS: [&str; 4] = ["variables", "constants", "statics", "entries"];

#[derive(Default)]
pub(super) struct AstCounts {
    pub(super) functions: usize,
    pub(super) structs: usize,
    pub(super) enums: usize,
    pub(super) traits: usize,
    pub(super) classes: usize,
    pub(super) imports: usize,
    pub(super) variables: usize,
    pub(super) pub_undocumented: usize,
    pub(super) todos: usize,
}
pub(crate) fn is_pub(node: &serde_json::Value) -> bool {
    if let Some(attrs) = node.get("attributes") {
        if let Some(v) = attrs.get("visibility").and_then(|x| x.as_str()) {
            return v.starts_with("pub");
        }
        if attrs.get("visibility").is_some() {
            return true;
        }
        if let Some(b) = attrs.get("is_public").and_then(|x| x.as_bool()) {
            return b;
        }
    }
    false
}
pub(crate) fn is_undocumented(node: &serde_json::Value) -> bool {
    if let Some(attrs) = node.get("attributes") {
        if let Some(val) = attrs.get("docstring") {
            if val.is_string() {
                return val.as_str().map(|s| s.trim().is_empty()).unwrap_or(true);
            }
            if val.is_null() {
                return true;
            }
            return false;
        }
        if let Some(obj) = attrs.as_object()
            && obj.contains_key("docstring")
        {
            let v = &obj["docstring"];
            if v.is_null() {
                return true;
            } else if let Some(s) = v.as_str() {
                return s.trim().is_empty();
            }
        }
        return true;
    }
    true
}
pub(super) fn effective_content_limit(limit: usize, serialized_len: usize) -> usize {
    if let Some(max_content) = std::env::var("IVALDI_MAX_CONTENT")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
    {
        if limit > 0 && limit < max_content {
            limit
        } else {
            max_content
        }
    } else if limit > 0 {
        limit
    } else {
        serialized_len
    }
}

/// TODO / FIXME / XXX lines in the comments vecq attributes to elements
/// (`source.leading` / `source.trailing`): doc comments and the comments
/// between elements. Comments inside a body are part of that element's
/// text and are not scanned (vecq emits no comment elements).
pub(crate) fn todos_from_trivia(json: &serde_json::Value) -> Vec<String> {
    let mut todos = Vec::new();
    walk_elements(json, |_, element| {
        let Some(source) = element.get("source") else {
            return;
        };
        for key in ["leading", "trailing"] {
            let Some(text) = source.get(key).and_then(|v| v.as_str()) else {
                continue;
            };
            for line in text.lines() {
                let up = line.to_uppercase();
                if up.contains("TODO") || up.contains("FIXME") || up.contains("XXX") {
                    todos.push(line.trim().to_string());
                }
            }
        }
    });
    todos
}

/// Number of elements under any of `keys`.
pub(crate) fn count_keys(json: &serde_json::Value, keys: &[&str]) -> usize {
    keys.iter()
        .filter_map(|k| json.get(*k).and_then(|v| v.as_array()))
        .map(|a| a.len())
        .sum()
}

pub(super) fn compute_ast_summary(path: &Path, enable_usages: bool) -> Option<AstSummary> {
    let content = std::fs::read_to_string(path).ok()?;
    let ftype = FileType::from_path(path);
    if ftype == FileType::Unknown {
        return None;
    }
    let json =
        crate::observe::vecq::block_on(parse_with_spans_opts(&content, ftype, enable_usages))
            .ok()?
            .ok()?;
    Some(ast_summary_from_json(&json, &content))
}

/// Project an already-parsed vecq JSON document into an AstSummary.
/// Shared with the slice lenses so one parse serves N projections.
pub(crate) fn ast_summary_from_json(json: &serde_json::Value, content: &str) -> AstSummary {
    let get_len = |k: &str| count_keys(json, &[k]);
    let functions = get_len("functions");
    let structs = get_len("structs");
    let enums = get_len("enums");
    let traits = get_len("traits");
    let classes = get_len("classes");
    let imports = get_len("imports");
    let variables = count_keys(json, &VARIABLE_KEYS);
    let todos = todos_from_trivia(json).len();
    let mut pub_undoc = 0;
    for key in ["functions", "structs", "enums", "traits", "classes"] {
        if let Some(arr) = json.get(key).and_then(|v| v.as_array()) {
            for node in arr {
                if is_pub(node) && is_undocumented(node) {
                    pub_undoc += 1;
                }
            }
        }
    }
    let lines = content.lines().count();
    let complexity = complexity_score(content);
    AstSummary {
        functions,
        structs,
        enums,
        traits,
        classes,
        imports,
        variables,
        pub_undocumented: pub_undoc,
        todos,
        lines,
        complexity,
        headers: get_len("headers"),
        list_items: get_len("list_items"),
        code_blocks: get_len("code_blocks"),
        tables: get_len("tables"),
        paragraphs: get_len("paragraphs"),
    }
}

/// Indentation depth of one line: every tab and every run of four spaces
/// is one level, in any mix (`\t  ` is one level, `\t    ` is two). Earlier
/// revisions counted spaces only (analyze_file) or exactly one leading tab
/// (analyze_dir), so a tab-indented file scored as flat.
pub(crate) fn indent_level(line: &str) -> u32 {
    let mut columns: u32 = 0;
    for c in line.chars() {
        match c {
            ' ' => columns += 1,
            '\t' => columns += 4,
            _ => break,
        }
    }
    columns / 4
}

/// The complexity score every analysis shares: indentation depth summed
/// over the lines plus one per line longer than 80 columns.
pub(crate) fn complexity_score(content: &str) -> u32 {
    let mut complexity: u32 = 0;
    for line in content.lines() {
        complexity += indent_level(line);
        if line.len() > 80 {
            complexity += 1;
        }
    }
    complexity
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_is_one_level_like_four_spaces() {
        assert_eq!(indent_level("    x"), 1);
        assert_eq!(indent_level("\tx"), 1);
        assert_eq!(indent_level("\t\tx"), 2);
        assert_eq!(indent_level("\t    x"), 2);
        assert_eq!(indent_level("  x"), 0);
        assert_eq!(indent_level("x"), 0);
    }

    #[test]
    fn complexity_is_the_same_for_tab_and_space_indentation() {
        let spaces = "a\n    b\n        c\n";
        let tabs = "a\n\tb\n\t\tc\n";
        assert_eq!(complexity_score(spaces), 3);
        assert_eq!(complexity_score(tabs), complexity_score(spaces));
    }
}
