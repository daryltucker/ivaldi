//! Pure projections over the collected walk+parse — no I/O in here.

use super::collect::{CollectedFile, Collection};
use crate::observe::analyze::{ast_summary_from_json, is_pub, is_undocumented};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

/// Annotated tree: same shape as analyze_dir's FileNode, each file carrying
/// `ast` (or `null` + `reason`) computed from the shared parse.
pub fn tree(root: &Path, collection: &Collection) -> Value {
    #[derive(Default)]
    struct Node {
        children: BTreeMap<String, Node>,
        file: Option<Value>,
    }

    let mut root_node = Node::default();
    let mut insert = |components: Vec<String>, mut leaf: Option<Value>| {
        let mut cursor = &mut root_node;
        let last = components.len().saturating_sub(1);
        for (i, comp) in components.into_iter().enumerate() {
            cursor = cursor.children.entry(comp).or_default();
            if i == last {
                cursor.file = leaf.take();
            }
        }
    };

    for dir in &collection.dirs {
        let comps: Vec<String> = dir.rel_path.split('/').map(String::from).collect();
        insert(comps, None);
    }
    for file in &collection.files {
        let comps: Vec<String> = file.rel_path.split('/').map(String::from).collect();
        insert(comps, Some(file_leaf(file)));
    }

    fn render(name: &str, node: &Node) -> Value {
        if let Some(leaf) = &node.file {
            let mut obj = leaf.clone();
            if let Some(o) = obj.as_object_mut() {
                o.insert("name".into(), json!(name));
            }
            return obj;
        }
        // Dirs first, then files, both name-sorted (analyze_dir contract).
        let mut dirs: Vec<Value> = Vec::new();
        let mut files: Vec<Value> = Vec::new();
        for (child_name, child) in &node.children {
            let rendered = render(child_name, child);
            if rendered
                .get("is_dir")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                dirs.push(rendered);
            } else {
                files.push(rendered);
            }
        }
        dirs.extend(files);
        json!({ "name": name, "is_dir": true, "children": dirs })
    }

    let root_name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| root.display().to_string());
    render(&root_name, &root_node)
}

fn file_leaf(file: &CollectedFile) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("is_dir".into(), json!(false));
    obj.insert("size".into(), json!(file.size));
    match (&file.json, &file.content) {
        (Some(json_doc), Some(content)) => {
            obj.insert(
                "ast".into(),
                json!(ast_summary_from_json(json_doc, content)),
            );
        }
        _ => {
            obj.insert("ast".into(), Value::Null);
            if let Some(reason) = &file.skip_reason {
                obj.insert("reason".into(), json!(reason.as_str()));
            }
        }
    }
    Value::Object(obj)
}

const STRUCTURAL_KEYS: [(&str, &str); 6] = [
    ("functions", "function"),
    ("structs", "struct"),
    ("enums", "enum"),
    ("traits", "trait"),
    ("classes", "class"),
    ("implementations", "impl"),
];

/// Flat symbol list: every element addressable via read_file/edit_file.
pub fn structural(collection: &Collection) -> Vec<Value> {
    let mut elements = Vec::new();
    for file in &collection.files {
        let Some(doc) = &file.json else { continue };
        for (key, element_type) in STRUCTURAL_KEYS {
            let Some(arr) = doc.get(key).and_then(|v| v.as_array()) else {
                continue;
            };
            for node in arr {
                elements.push(json!({
                    "file": file.rel_path,
                    "name": node.get("name").cloned().unwrap_or(Value::Null),
                    "element_type": element_type,
                    "line_start": node.get("line_start").cloned().unwrap_or(Value::Null),
                    "line_end": node.get("line_end").cloned().unwrap_or(Value::Null),
                    "crumbtrail": node.get("crumbtrail").cloned().unwrap_or(Value::Null),
                    "visibility": node.pointer("/attributes/visibility").cloned().unwrap_or(Value::Null),
                    "docstring": node.pointer("/attributes/docstring").cloned().unwrap_or(Value::Null),
                }));
            }
        }
    }
    elements
}

/// Markdown element keys the docs lens lists, in the order shown.
const MARKDOWN_KEYS: [&str; 5] = [
    "headers",
    "list_items",
    "code_blocks",
    "tables",
    "paragraphs",
];

/// Markdown structure per file (+ every element with its section
/// crumbtrail) and undocumented-pub debt across code files.
/// Returns (per-file summaries, markdown elements, undocumented pubs).
pub fn docs(collection: &Collection) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let mut markdown = Vec::new();
    let mut elements = Vec::new();
    let mut undocumented = Vec::new();
    for file in &collection.files {
        let Some(doc) = &file.json else { continue };
        let count = |k: &str| {
            doc.get(k)
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0)
        };
        let md_counts: Vec<usize> = MARKDOWN_KEYS.iter().map(|k| count(k)).collect();
        if md_counts.iter().any(|&c| c > 0) {
            markdown.push(json!({
                "file": file.rel_path,
                "headers": md_counts[0],
                "list_items": md_counts[1],
                "code_blocks": md_counts[2],
                "tables": md_counts[3],
                "paragraphs": md_counts[4],
            }));
            for key in MARKDOWN_KEYS {
                let Some(arr) = doc.get(key).and_then(|v| v.as_array()) else {
                    continue;
                };
                for node in arr {
                    // The section an element sits under, the way code
                    // elements show `impl T`: the crumbtrail shows the
                    // heading path the element belongs to.
                    let crumbtrail = crate::markdown::sections::heading_path(node)
                        .filter(|p| !p.is_empty())
                        .map(|p| Value::String(p.join(" > ")))
                        .unwrap_or(Value::Null);
                    let preview: String = node
                        .get("content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .take(80)
                        .collect();
                    elements.push(json!({
                        "file": file.rel_path,
                        "element_type": node.get("type").cloned().unwrap_or(Value::Null),
                        "name": node.get("name").cloned().unwrap_or(Value::Null),
                        "preview": preview,
                        "line_start": node.get("line_start").cloned().unwrap_or(Value::Null),
                        "line_end": node.get("line_end").cloned().unwrap_or(Value::Null),
                        "crumbtrail": crumbtrail,
                    }));
                }
            }
        }
        for (key, element_type) in STRUCTURAL_KEYS {
            let Some(arr) = doc.get(key).and_then(|v| v.as_array()) else {
                continue;
            };
            for node in arr {
                if is_pub(node) && is_undocumented(node) {
                    undocumented.push(json!({
                        "file": file.rel_path,
                        "name": node.get("name").cloned().unwrap_or(Value::Null),
                        "element_type": element_type,
                        "line_start": node.get("line_start").cloned().unwrap_or(Value::Null),
                        "line_end": node.get("line_end").cloned().unwrap_or(Value::Null),
                    }));
                }
            }
        }
    }
    elements.sort_by(|a, b| {
        (a["file"].as_str(), a["line_start"].as_u64())
            .cmp(&(b["file"].as_str(), b["line_start"].as_u64()))
    });
    (markdown, elements, undocumented)
}

/// Size/language/depth histograms + largest files. Returns (largest_truncated, value).
pub fn shape(collection: &Collection, offset: usize, cap: usize) -> (bool, Value) {
    let mut by_language: BTreeMap<String, (usize, usize, u64)> = BTreeMap::new();
    let mut by_depth: BTreeMap<usize, usize> = BTreeMap::new();
    let mut largest: Vec<(String, usize, u64)> = Vec::new();

    for file in &collection.files {
        let lines = file
            .content
            .as_ref()
            .map(|c| c.lines().count())
            .unwrap_or(0);
        let lang = file
            .language
            .clone()
            .unwrap_or_else(|| "unknown".to_string());
        let entry = by_language.entry(lang).or_default();
        entry.0 += 1;
        entry.1 += lines;
        entry.2 += file.size;
        *by_depth.entry(file.depth).or_default() += 1;
        largest.push((file.rel_path.clone(), lines, file.size));
    }
    largest.sort_by_key(|entry| std::cmp::Reverse(entry.2));

    let start = offset.min(largest.len());
    let mut page: Vec<(String, usize, u64)> = largest.into_iter().skip(start).collect();
    let default_cap = 20;
    let effective = if cap > 0 { cap } else { default_cap };
    let truncated = page.len() > effective;
    page.truncate(effective);

    let value = json!({
        "by_language": by_language.iter().map(|(k, (files, lines, bytes))| {
            (k.clone(), json!({ "files": files, "lines": lines, "bytes": bytes }))
        }).collect::<serde_json::Map<String, Value>>(),
        "by_depth": by_depth.iter().map(|(k, v)| (k.to_string(), json!(v)))
            .collect::<serde_json::Map<String, Value>>(),
        "largest": page.into_iter().map(|(file, lines, bytes)| {
            json!({ "file": file, "lines": lines, "bytes": bytes })
        }).collect::<Vec<Value>>(),
    });
    (truncated, value)
}
