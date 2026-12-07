//! Heading-path resolution over a vecq Markdown document.
//!
//! vecq semantics: `heading_path` is the list of
//! headings an element lies under, outermost first; a heading's OWN path is
//! its ancestors', so the section `["Title", "Tasks"]` is the header named
//! `Tasks` whose path is `["Title"]`, and its direct content is every element
//! whose path equals `["Title", "Tasks"]`.

use crate::observe::vecq::{ElementSpan, span_of, walk_elements};
use serde_json::Value;

/// How many real paths a refusal lists.
const LISTED_PATHS: usize = 20;

/// A resolved section of one Markdown document.
pub struct Section<'a> {
    /// The requested path, trimmed.
    pub path: Vec<String>,
    /// The header element that opens the section (None only for the
    /// document root, `[]`).
    pub heading: Option<&'a Value>,
    /// Elements whose heading path equals the section's (its own content).
    pub direct: Vec<&'a Value>,
    /// Elements under the section or any of its subsections, in document
    /// order (direct content included).
    pub descendants: Vec<&'a Value>,
}

/// A section that is not in the file: the paths that are.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SectionRefusal {
    pub requested: Vec<String>,
    pub available: Vec<Vec<String>>,
    pub available_truncated: bool,
}

impl SectionRefusal {
    pub fn message(&self) -> String {
        let shown: Vec<String> = self.available.iter().map(|p| p.join(" > ")).collect();
        format!(
            "No section {:?} in this file. Sections present: {}{}",
            self.requested.join(" > "),
            if shown.is_empty() {
                "(none)".to_string()
            } else {
                shown.join("; ")
            },
            if self.available_truncated { " …" } else { "" }
        )
    }
}

/// The `heading_path` vecq attached to an element.
pub fn heading_path(element: &Value) -> Option<Vec<String>> {
    element
        .pointer("/attributes/heading_path")?
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .collect()
        })
}

/// A header's own section path: its ancestors plus its name.
fn header_section_path(header: &Value) -> Option<Vec<String>> {
    let mut path = heading_path(header)?;
    path.push(header.get("name")?.as_str()?.trim().to_string());
    Some(path)
}

/// Every section the file has, in document order.
pub fn section_paths(json: &Value) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    walk_elements(json, |key, element| {
        if key == "headers"
            && let Some(path) = header_section_path(element)
        {
            paths.push(path);
        }
    });
    paths
}

/// The header whose text (with or without `#` marks) is `text`, as a path.
/// Supports the string form of `append_to_section`'s `section`.
pub fn path_of_header_text(json: &Value, text: &str) -> Option<Vec<String>> {
    let wanted = text.trim_start_matches('#').trim();
    let mut found = None;
    walk_elements(json, |key, element| {
        if found.is_none()
            && key == "headers"
            && element.get("name").and_then(|v| v.as_str()).map(str::trim) == Some(wanted)
        {
            found = header_section_path(element);
        }
    });
    found
}

/// Resolve `path` against the document. `[]` is the document root.
pub fn resolve_section<'a>(
    json: &'a Value,
    path: &[String],
) -> Result<Section<'a>, SectionRefusal> {
    let path: Vec<String> = path.iter().map(|s| s.trim().to_string()).collect();
    let mut heading = None;
    let mut direct = Vec::new();
    let mut descendants = Vec::new();
    walk_elements(json, |key, element| {
        let Some(hp) = heading_path(element) else {
            return;
        };
        if key == "headers" && header_section_path(element).as_deref() == Some(&path) {
            heading = Some(element);
            return;
        }
        if hp.starts_with(&path) {
            if hp == path {
                direct.push(element);
            }
            descendants.push(element);
        }
    });
    if heading.is_none() && !path.is_empty() {
        let all = section_paths(json);
        let truncated = all.len() > LISTED_PATHS;
        return Err(SectionRefusal {
            requested: path,
            available: all.into_iter().take(LISTED_PATHS).collect(),
            available_truncated: truncated,
        });
    }
    descendants.sort_by_key(|e| span_of(e).map(|s| s.start).unwrap_or(0));
    direct.sort_by_key(|e| span_of(e).map(|s| s.start).unwrap_or(0));
    Ok(Section {
        path,
        heading,
        direct,
        descendants,
    })
}

impl Section<'_> {
    /// Byte where the section's text begins (its heading, or byte 0).
    pub fn start_byte(&self) -> Option<usize> {
        match self.heading {
            Some(h) => span_of(h).map(|s| s.start),
            None => Some(0),
        }
    }

    /// Byte just past the section: after the last descendant's trailing
    /// trivia, or after the heading's when the section is empty.
    pub fn end_byte(&self) -> Option<usize> {
        let last = self
            .descendants
            .iter()
            .filter_map(|e| span_of(e))
            .map(|s| s.trailing_end())
            .max();
        match (last, self.heading.and_then(span_of)) {
            (Some(end), Some(h)) => Some(end.max(h.trailing_end())),
            (Some(end), None) => Some(end),
            (None, Some(h)) => Some(h.trailing_end()),
            (None, None) => None,
        }
    }

    /// Byte just past the section's OWN content — its direct elements, which
    /// all precede its first subsection heading — or past its heading when it
    /// has none. Where `append_to_section position: end` inserts: "add X to
    /// the list" is List[A, B, C, X], not the last subsection's list — an
    /// operator amendment: append at end targets the section's own content,
    /// never a subsection's list.
    pub fn own_end_byte(&self) -> Option<usize> {
        let last = self
            .direct
            .iter()
            .filter(|e| e.get("type").and_then(Value::as_str) != Some("header"))
            .filter_map(|e| span_of(e))
            .map(|s| s.trailing_end())
            .max();
        match (last, self.heading.and_then(span_of)) {
            (Some(end), Some(h)) => Some(end.max(h.trailing_end())),
            (Some(end), None) => Some(end),
            (None, Some(h)) => Some(h.trailing_end()),
            (None, None) => None,
        }
    }

    /// Byte just past the heading line (and the blank line after it, if
    /// any): where content inserted at the START of the section goes.
    pub fn after_heading_byte(&self, content: &str) -> Option<usize> {
        let h: ElementSpan = span_of(self.heading?)?;
        let mut at = h.trailing_end();
        if content.as_bytes().get(at) == Some(&b'\n') {
            at += 1;
        }
        Some(at)
    }

    /// Does `element` sit directly in this section?
    pub fn contains_direct(&self, element: &Value) -> bool {
        heading_path(element).as_deref() == Some(&self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::observe::vecq::parse_with_spans;
    use vecq::FileType;

    const MD: &str = "# Title\n\n## Tasks\n\n- [ ] first item\n- [x] second item\n\n### Sub\n\n- [ ] nested item\n\n## Notes\n\nText.\n";

    async fn doc() -> Value {
        parse_with_spans(MD, FileType::Markdown).await.unwrap()
    }

    #[tokio::test]
    async fn paths_are_listed_in_document_order() {
        let json = doc().await;
        let paths: Vec<String> = section_paths(&json).iter().map(|p| p.join("/")).collect();
        assert_eq!(
            paths,
            ["Title", "Title/Tasks", "Title/Tasks/Sub", "Title/Notes"]
        );
    }

    #[tokio::test]
    async fn direct_content_excludes_subsections_descendants_include_them() {
        let json = doc().await;
        let s = resolve_section(&json, &["Title".into(), "Tasks".into()]).unwrap();
        assert_eq!(s.heading.unwrap()["name"], "Tasks");
        let mut direct: Vec<&str> = s
            .direct
            .iter()
            .map(|e| e["type"].as_str().unwrap())
            .collect();
        direct.sort();
        // The `### Sub` header is direct content of Tasks (its own path is
        // its ancestors'); Sub's list and item are descendants only.
        assert_eq!(direct, ["header", "list", "list_item", "list_item"]);
        assert_eq!(s.descendants.len(), 6);
        assert_eq!(
            s.end_byte(),
            Some(82),
            "after `- [ ] nested item` + list trailing"
        );
        assert_eq!(s.after_heading_byte(MD), Some(19));
    }

    #[tokio::test]
    async fn missing_section_lists_the_real_paths() {
        let json = doc().await;
        let Err(err) = resolve_section(&json, &["Title".into(), "Nope".into()]) else {
            panic!("resolved a section that is not there");
        };
        assert!(
            err.message().contains("Title > Tasks > Sub"),
            "{}",
            err.message()
        );
    }

    #[tokio::test]
    async fn header_text_maps_to_its_path() {
        let json = doc().await;
        assert_eq!(
            path_of_header_text(&json, "## Sub"),
            Some(vec!["Title".into(), "Tasks".into(), "Sub".into()])
        );
        assert_eq!(path_of_header_text(&json, "Nope"), None);
    }
}
