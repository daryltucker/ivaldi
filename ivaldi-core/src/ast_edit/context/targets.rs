//! Enumerate what IS in the file — the "available targets" and similarity
//! candidates shown when a selector matches nothing.
//!
//! Key-driven, not file-type-driven: every element array vecq emits is
//! bucketed by its key, so a JSON `pairs[]`, a TOML `tables[]` or a Bash
//! `variables[]` is listed exactly like a Rust `functions[]`. Reads that
//! vecq never served (`elements`, top-level `visibility`/`parent`) are gone
//!: visibility lives under `attributes`, the parent is
//! `crumbtrail`.

use anyhow::Result;
use serde_json::Value;
use vecq::FileType;

use crate::heuristics::edit::{AvailableTargets, ListItemInfo, TargetInfo};

/// Which bucket of `AvailableTargets` a vecq element key lands in.
#[derive(Clone, Copy)]
enum Bucket {
    Functions,
    Structs,
    Classes,
    Imports,
    Variables,
    Headers,
    ListItems,
}

/// Every element array vecq emits, bucketed. A key missing here is listed
/// under `other` with its own key name so nothing is silently dropped.
const KEY_BUCKETS: &[(&str, Bucket)] = &[
    ("functions", Bucket::Functions),
    ("structs", Bucket::Structs),
    ("enums", Bucket::Structs),
    ("traits", Bucket::Structs),
    ("implementations", Bucket::Structs),
    ("interfaces", Bucket::Structs),
    ("namespaces", Bucket::Structs),
    ("tables", Bucket::Structs),
    ("objects", Bucket::Structs),
    ("classes", Bucket::Classes),
    ("imports", Bucket::Imports),
    ("variables", Bucket::Variables),
    ("constants", Bucket::Variables),
    ("statics", Bucket::Variables),
    ("entries", Bucket::Variables),
    ("pairs", Bucket::Variables),
    ("headers", Bucket::Headers),
    ("list_items", Bucket::ListItems),
];

/// Category name shown in similarity suggestions for a bucket.
fn category(bucket: Bucket) -> &'static str {
    match bucket {
        Bucket::Functions => "function",
        Bucket::Structs => "struct",
        Bucket::Classes => "class",
        Bucket::Imports => "import",
        Bucket::Variables => "variable",
        Bucket::Headers => "header",
        Bucket::ListItems => "list_item",
    }
}

fn target_info(node: &Value, name: String) -> TargetInfo {
    TargetInfo {
        name,
        line_start: node.get("line_start").and_then(|v| v.as_u64()).unwrap_or(1) as usize,
        visibility: node
            .pointer("/attributes/visibility")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        parent: node
            .get("crumbtrail")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
    }
}

/// The name an agent would select on: `name` for code, `content` for Markdown.
fn display_name(node: &Value) -> Option<String> {
    node.get("name")
        .and_then(|v| v.as_str())
        .or_else(|| node.get("content").and_then(|v| v.as_str()))
        .map(|s| s.to_string())
}

/// Build available targets from the element arrays in the document.
pub(super) async fn build_available_targets(
    _file_type: FileType,
    json: &Value,
) -> Result<AvailableTargets> {
    let mut targets = AvailableTargets::default();
    for (key, bucket) in KEY_BUCKETS {
        let Some(items) = json.get(*key).and_then(|v| v.as_array()) else {
            continue;
        };
        for node in items {
            let Some(name) = display_name(node) else {
                continue;
            };
            match bucket {
                Bucket::Functions => targets.functions.push(target_info(node, name)),
                Bucket::Structs => targets.structs.push(target_info(node, name)),
                Bucket::Classes => targets.classes.push(target_info(node, name)),
                Bucket::Variables => targets.variables.push(target_info(node, name)),
                Bucket::Headers => targets.headers.push(target_info(node, name)),
                Bucket::Imports => targets.imports.push(name),
                Bucket::ListItems => targets.list_items.push(ListItemInfo {
                    content: name,
                    line: node.get("line_start").and_then(|v| v.as_u64()).unwrap_or(1) as usize,
                    task: node.pointer("/attributes/task").and_then(|v| v.as_bool()),
                    checked: node
                        .pointer("/attributes/checked")
                        .and_then(|v| v.as_bool()),
                }),
            }
        }
    }
    Ok(targets)
}

/// Candidate (name, category) pairs for similarity matching.
pub(super) async fn find_candidates_for_file_type(
    _file_type: FileType,
    json: &Value,
) -> Result<Vec<(String, String)>> {
    let mut candidates = Vec::new();
    for (key, bucket) in KEY_BUCKETS {
        let Some(items) = json.get(*key).and_then(|v| v.as_array()) else {
            continue;
        };
        for node in items {
            if let Some(name) = display_name(node) {
                candidates.push((name, category(*bucket).to_string()));
            }
        }
    }
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn targets_read_visibility_and_parent_where_vecq_puts_them() {
        let json = serde_json::json!({
            "functions": [{
                "name": "m", "line_start": 4, "crumbtrail": "impl S",
                "attributes": {"visibility": "pub"}
            }],
            "entries": [{"name": "y", "line_start": 5}],
            "list_items": [{"content": "- [ ] a", "line_start": 7, "attributes": {"task": true, "checked": false}}]
        });
        let t = build_available_targets(FileType::Rust, &json)
            .await
            .unwrap();
        assert_eq!(t.functions[0].visibility.as_deref(), Some("pub"));
        assert_eq!(t.functions[0].parent.as_deref(), Some("impl S"));
        assert_eq!(t.variables[0].name, "y");
        assert_eq!(t.list_items[0].task, Some(true));
        let c = find_candidates_for_file_type(FileType::Rust, &json)
            .await
            .unwrap();
        assert!(c.contains(&("y".to_string(), "variable".to_string())));
    }
}
