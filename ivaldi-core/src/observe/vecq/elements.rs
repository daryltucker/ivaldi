//! Walking a vecq element document: every element once, with its JSON key.
//!
//! vecq lists a nested element twice — under its own category array
//! (`.functions[]` holds a method) AND as a `children[]` entry of its parent.
//! `walk_elements` visits each element exactly once, keyed by span when the
//! document carries spans (it always does through `parse_with_spans`).

use serde_json::Value;
use std::collections::HashSet;

/// Keys of a vecq document that are not element arrays.
const NON_ELEMENT_KEYS: [&str; 4] = ["metadata", "file_type", "file", "module"];

/// Visit every element object of a vecq JSON document exactly once.
/// `visit(key, element)` receives the top-level category key the element
/// was reached through (`"functions"`, `"list_items"`, …).
pub fn walk_elements<'a>(doc: &'a Value, mut visit: impl FnMut(&'a str, &'a Value)) {
    let Some(map) = doc.as_object() else { return };
    // Keyed by (type, span): a one-item Markdown list and its item share a
    // span and are two elements.
    let mut seen: HashSet<(String, usize, usize)> = HashSet::new();
    for (key, value) in map {
        if NON_ELEMENT_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(items) = value.as_array() else {
            continue;
        };
        for item in items {
            walk_one(key, item, &mut seen, &mut visit);
        }
    }
}

fn walk_one<'a>(
    key: &'a str,
    element: &'a Value,
    seen: &mut HashSet<(String, usize, usize)>,
    visit: &mut impl FnMut(&'a str, &'a Value),
) {
    if !element.is_object() {
        return;
    }
    let kind = element
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if let Some(span) = super::span_of(element)
        && !seen.insert((kind, span.start, span.end))
    {
        return;
    }
    visit(key, element);
    if let Some(children) = element.get("children").and_then(|v| v.as_array()) {
        for child in children {
            walk_one(key, child, seen, visit);
        }
    }
}

/// A human label for an element: `function alpha`, `header Tasks`,
/// `list_item "- [ ] first item"`.
pub fn element_label(element: &Value) -> String {
    let kind = element
        .get("type")
        .and_then(|v| v.as_str())
        .unwrap_or("element");
    if let Some(name) = element.get("name").and_then(|v| v.as_str()) {
        return format!("{kind} {name}");
    }
    let content = element
        .get("content")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("");
    let preview: String = content.chars().take(40).collect();
    format!("{kind} {preview:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_visits_a_nested_method_once() {
        let doc = serde_json::json!({
            "metadata": {"line_count": 3},
            "functions": [{"type": "function", "name": "m", "source": {"start": 10, "end": 20}}],
            "classes": [{
                "type": "class", "name": "K", "source": {"start": 0, "end": 30},
                "children": [{"type": "function", "name": "m", "source": {"start": 10, "end": 20}}]
            }]
        });
        let mut seen = Vec::new();
        walk_elements(&doc, |key, e| {
            seen.push(format!("{key}:{}", e["name"].as_str().unwrap()))
        });
        seen.sort();
        assert_eq!(seen, vec!["classes:K", "functions:m"]);
    }

    #[test]
    fn labels_name_or_preview() {
        let f = serde_json::json!({"type": "function", "name": "alpha"});
        assert_eq!(element_label(&f), "function alpha");
        let li = serde_json::json!({"type": "list_item", "content": "- [ ] first item\nmore"});
        assert_eq!(element_label(&li), "list_item \"- [ ] first item\"");
    }
}
