//! # Append to Section Tool
//!
//! ## PURPOSE
//! Semantic content appending to document sections without line number math.
//!
//! ## PHILOSOPHY
//! Instead of: "Find line 25, insert after the Features header"
//! We do:    "Add this to the Features section"
//!
//! ## USAGE
//! append_to_section(path, section="## Features", content="- [ ] New feature", position="end")
//! - Finds the section boundary using AST
//! - Inserts content at the correct location
//! - Preserves document structure and formatting

use crate::IvaldiResponse;
use crate::error::IvaldiError;
use crate::undo::Journal;
use serde::{Deserialize, Serialize};
use vecq::FileType;

mod code;
mod json;
mod markdown;

/// Arguments for the append_to_section tool
///
/// **Behavior**: Semantic append — "add this to the Features section" —
/// no line-number math. Markdown sections are addressed by heading path
/// (`["Title", "Tasks"]`) or by header text (`"## Features"`).
/// `position: end` lands after the section's own content and before its
/// first subsection; to add inside a subsection, address the subsection by
/// its own path. Rust/Go: structs/functions by name.
/// **Usage**: `{ "path": "README.md", "section": ["Title", "Tasks"], "content": "- [ ] new", "position": "end" }`.
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppendToSectionArgs {
    /// Path to the file
    pub path: std::path::PathBuf,
    // NOTE (plain comment, NOT a doc comment: the
    // `///` text below is served to clients as the property description
    // and must stay user-facing). schemars 0.8 emits this field as
    // `allOf: [{$ref: "#/definitions/SectionSelector"}]`, the shape a
    // client stringified an array argument against. The server's schema
    // normaliser (ivaldi-server/build_schemas.rs, inline_refs) now inlines
    // every definition, so the served field is a plain
    // `anyOf: [array, string]` with this description. The Deserialize
    // rescue on SectionSelector stays as the second layer: array,
    // stringified array, and name all resolve whatever the client sends.
    /// Section selector: a heading path (array, outermost first) or a
    /// header/struct/function name (string). A JSON-serialized array
    /// (`"[\"Title\", \"Tasks\"]"`) is also accepted as a heading path —
    /// some MCP clients stringify array arguments they cannot resolve in
    /// the served schema; all three shapes are accepted.
    pub section: SectionSelector,
    /// Content to append
    pub content: String,
    /// Where to insert: "end", "start", "after_header" (markdown-specific)
    pub position: InsertPosition,
}

// NOTE (plain comment, NOT a doc comment — `///` text is served to clients
// in the schema's definition description): Deserialize is hand-written (see
// the impl below) to tolerate a client that stringifies the array; Serialize stays
// untagged-derived so the wire form of a selector is unchanged (array for
// Path, string for Name).
/// A section address: a Markdown heading path, or a name (header text,
/// struct, function).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum SectionSelector {
    /// Heading path, outermost first: `["Title", "Tasks"]` (Markdown only)
    Path(Vec<String>),
    /// Header text (`"## Features"` or `"Features"`), struct or function name
    Name(String),
}

/// Manual `Deserialize`: accepts the array a client may have stringified.
///
/// The wire contract accepts three shapes for `section`:
///
/// 1. A native JSON array — the primary heading-path form,
///    `["Title", "Tasks"]`.
/// 2. A native string — header text / struct / function name.
/// 3. **(stringified array)** A *string whose contents are a JSON array of
///    strings*, e.g. `"[\"Title\", \"Tasks\"]"`.
///
/// Shape 3 exists because of a defect at the MCP parameter boundary, not
/// in this crate. The schema served for `section` used to be
/// `allOf: [{$ref: "#/definitions/SectionSelector"}]` resolving to
/// `anyOf: [array, string]`; clients that cannot resolve `$ref`/union
/// shapes serialized the array argument to a string before sending it.
/// The untagged derive then matched the `Name` variant and the Markdown
/// resolver searched for a header literally named `["Title", "Tasks"]` —
/// the reported `Header '["Project", "Backend"]' not found`, even though
/// the same response's advisory listed that very section as present.
///
/// Rescuing here — at the type that owns the contract — fixes every
/// deserialization site (MCP stdio, HTTP, tests) at once, and is verified
/// end-to-end by `tests/tier4_append_to_section.py`. A plain string keeps
/// its documented meaning; only a string that parses as a JSON array of
/// strings is reinterpreted. The sole casualty is the pathological case
/// of a header whose text is exactly a JSON string array — and even then
/// the error advisory lists the real paths, so recovery is one retry away.
///
/// JSON-only by construction: `serde_json::Value` is the intermediate.
/// Every deserialization site for this type in the workspace is
/// `serde_json` (the MCP boundary is JSON-RPC; the CLI does not consume
/// these args); no non-self-describing format does.
impl<'de> Deserialize<'de> for SectionSelector {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::Array(items) => {
                let mut path = Vec::with_capacity(items.len());
                for item in items {
                    match item {
                        serde_json::Value::String(s) => path.push(s),
                        other => {
                            return Err(D::Error::custom(format!(
                                "section path elements must be strings, found {}",
                                other
                            )));
                        }
                    }
                }
                Ok(Self::Path(path))
            }
            serde_json::Value::String(text) => {
                // A JSON-serialized heading path delivered as a
                // string by a schema-confused client. Anything that does not
                // parse as a JSON array of strings is the documented Name
                // form (header text / struct / function name).
                match serde_json::from_str::<Vec<String>>(&text) {
                    Ok(parsed) => Ok(Self::Path(parsed)),
                    Err(_) => Ok(Self::Name(text)),
                }
            }
            other => Err(D::Error::custom(format!(
                "section must be a heading-path array or a name string, found {}",
                other
            ))),
        }
    }
}

impl SectionSelector {
    pub fn display(&self) -> String {
        match self {
            Self::Path(p) => p.join(" > "),
            Self::Name(n) => n.clone(),
        }
    }
    /// The plain name for code sections (structs/functions have no paths).
    pub fn name(&self) -> Option<&str> {
        match self {
            Self::Name(n) => Some(n),
            Self::Path(_) => None,
        }
    }
}

impl From<&str> for SectionSelector {
    fn from(s: &str) -> Self {
        Self::Name(s.to_string())
    }
}

/// Insertion positions
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InsertPosition {
    /// Append to end of section
    End,
    /// Insert at start of section (after header)
    Start,
    /// For markdown: insert after header line but before content
    AfterHeader,
}

/// Result of appending to section
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AppendResult {
    pub path: std::path::PathBuf,
    pub section: SectionSelector,
    pub inserted_at_line: usize,
    pub section_bounds: SectionBounds,
    pub content_length: usize,
}

/// Section boundaries
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct SectionBounds {
    pub start_line: usize,
    pub end_line: usize,
    pub section_type: SectionType,
}

/// Types of sections we can append to
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SectionType {
    MarkdownHeader,
    CodeStruct,
    CodeFunction,
    CodeImpl,
    JsonObject,
    Unknown,
}

/// Append content to a section in a file
pub async fn append_to_section(
    root: &std::path::Path,
    args: AppendToSectionArgs,
    journal: &Journal,
) -> IvaldiResponse<AppendResult> {
    // 1. Read and parse the file
    let content = match std::fs::read_to_string(&args.path) {
        Ok(c) => c,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };

    // 2. Determine file type and parse
    let file_type = FileType::from_path(&args.path);

    match file_type {
        FileType::Markdown => markdown::append(&content, root, args, journal).await,
        FileType::Rust | FileType::Python | FileType::Go | FileType::C | FileType::Cpp => {
            code::append(&content, file_type, root, args, journal).await
        }
        FileType::Json => json::append(&content, root, args, journal).await,
        _ => IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
            "append_to_section not supported for file type: {:?}",
            file_type
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three accepted wire shapes, plus the rejected ones.
    /// These pin the manual Deserialize at the type level; the MCP-wire
    /// proof lives in tests/tier4_append_to_section.py.
    #[test]
    fn section_selector_deserializes_all_accepted_shapes() {
        // 1. Native array — the primary documented form.
        let v = serde_json::json!(["Project", "Backend"]);
        let s: SectionSelector = serde_json::from_value(v).unwrap();
        assert_eq!(
            s,
            SectionSelector::Path(vec!["Project".into(), "Backend".into()])
        );

        // 2. Native string — header text / struct / function name.
        let v = serde_json::json!("## Features");
        let s: SectionSelector = serde_json::from_value(v).unwrap();
        assert_eq!(s, SectionSelector::Name("## Features".into()));

        // 3. JSON-serialized array delivered as a string.
        //    This is exactly what a schema-confused client sends when it
        //    cannot resolve the served union shape.
        let v = serde_json::json!("[\"Project\", \"Backend\"]");
        let s: SectionSelector = serde_json::from_value(v).unwrap();
        assert_eq!(
            s,
            SectionSelector::Path(vec!["Project".into(), "Backend".into()])
        );

        // Serialization variants of the rescue (spacing, single element).
        let v = serde_json::json!(r#"["Solo"]"#);
        let s: SectionSelector = serde_json::from_value(v).unwrap();
        assert_eq!(s, SectionSelector::Path(vec!["Solo".into()]));
    }

    #[test]
    fn section_selector_rescue_does_not_hijack_plain_strings() {
        // A plain name that merely LOOKS array-ish must stay Name.
        for text in ["Backend", "## Notes", "not json [", "[]x", "{\"a\":1}"] {
            let v = serde_json::json!(text);
            let s: SectionSelector = serde_json::from_value(v).unwrap();
            assert_eq!(s, SectionSelector::Name(text.into()), "text: {text:?}");
        }
    }

    #[test]
    fn section_selector_rejects_malformed_shapes() {
        // Array with non-string elements: not a valid heading path.
        let v = serde_json::json!(["Project", 42]);
        assert!(serde_json::from_value::<SectionSelector>(v).is_err());

        // Stringified array with non-string elements: rescue must not fire;
        // falls through to Name, which the resolver will refuse loudly.
        let v = serde_json::json!("[\"Project\", 42]");
        let s: SectionSelector = serde_json::from_value(v).unwrap();
        assert_eq!(s, SectionSelector::Name("[\"Project\", 42]".into()));

        // Numbers and objects were never valid.
        assert!(serde_json::from_value::<SectionSelector>(serde_json::json!(42)).is_err());
        assert!(serde_json::from_value::<SectionSelector>(serde_json::json!({"a": 1})).is_err());
    }

    #[test]
    fn section_selector_serialize_unchanged() {
        // The rescue is deserialize-only: the wire form of a selector must
        // stay array-for-Path / string-for-Name (AppendResult echoes it).
        let s = SectionSelector::Path(vec!["Title".into(), "Tasks".into()]);
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!(["Title", "Tasks"])
        );
        let s = SectionSelector::Name("Backend".into());
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::json!("Backend")
        );
    }

    #[test]
    fn append_args_full_deserialization_matrix() {
        // The server dispatch path: from_value::<AppendToSectionArgs>.
        // Every accepted section shape must survive the full-args parse.
        fn parse(section: serde_json::Value) -> AppendToSectionArgs {
            let v = serde_json::json!({
                "path": "tasks.md",
                "section": section,
                "content": "- [ ] Ship it",
                "position": "end",
            });
            serde_json::from_value(v).unwrap()
        }

        let expected_path = SectionSelector::Path(vec!["Project".into(), "Backend".into()]);

        // Native array and stringified array both resolve to Path — the
        // Invariant: the stringified form and the primary form are the
        // same selector after deserialization.
        for section in [
            serde_json::json!(["Project", "Backend"]),
            serde_json::json!("[\"Project\", \"Backend\"]"),
        ] {
            let args = parse(section);
            assert_eq!(args.section, expected_path);
            assert_eq!(args.content, "- [ ] Ship it");
            assert!(matches!(args.position, InsertPosition::End));
        }

        // A plain name stays Name (header-text form untouched).
        let args = parse(serde_json::json!("Backend"));
        assert_eq!(args.section, SectionSelector::Name("Backend".into()));
    }
}
