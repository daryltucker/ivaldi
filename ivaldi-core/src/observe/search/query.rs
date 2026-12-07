//! Query-string construction for search_code: Power Mode (raw jq) and
//! Friendly Mode (category + name_pattern) both normalize to a slurped
//! `.[] | ...` query over the aggregated per-file ASTs.
//!
//! `CATEGORIES` is the one list of friendly categories. The tool docs and
//! `docs/AGENTS.md` are tested against it (`tests.rs`), so a category that
//! vecq does not emit cannot be advertised (`comments`,
//! `paragraph`, `image` were dead for two releases).

use super::SearchCodeArgs;
use crate::IvaldiResponse;
use crate::error::IvaldiError;

/// One friendly category: its name, the jq selector it expands to, and
/// whether `name_pattern` filters `content` (Markdown) or `name` (code).
pub struct Category {
    pub name: &'static str,
    pub selector: &'static str,
    pub match_content: bool,
}

const fn code(name: &'static str, selector: &'static str) -> Category {
    Category {
        name,
        selector,
        match_content: false,
    }
}
const fn text(name: &'static str, selector: &'static str) -> Category {
    Category {
        name,
        selector,
        match_content: true,
    }
}

/// Every friendly category, in the order the docs list them. Each selector
/// names a key vecq emits (vecq `man --agent`, THE ELEMENT CONTRACT).
pub const CATEGORIES: &[Category] = &[
    code("functions", ".functions[]?"),
    code("classes", ".classes[]?"),
    code("structs", ".structs[]?"),
    code("enums", ".enums[]?"),
    code("traits", ".traits[]?"),
    code("implementations", ".implementations[]?"),
    code("interfaces", ".interfaces[]?"),
    code("namespaces", ".namespaces[]?"),
    code("imports", ".imports[]?"),
    // Rust constants/statics are their own vecq keys.
    code("variables", "(.variables[]?, .constants[]?, .statics[]?)"),
    code("module", ".module? | select(. != null)"),
    code("blocks", ".blocks[]?"),
    code("pairs", ".pairs[]?"),
    code("objects", ".objects[]?"),
    code("tables", ".tables[]?"),
    code("entries", ".entries[]?"),
    text("headers", ".headers[]?"),
    text("list_items", ".list_items[]?"),
    text("lists", ".lists[]?"),
    text("code_blocks", ".code_blocks[]?"),
    text("paragraphs", ".paragraphs[]?"),
    text("links", ".links[]?"),
    text("images", ".images[]?"),
];

pub fn category_names() -> Vec<&'static str> {
    CATEGORIES.iter().map(|c| c.name).collect()
}

/// Exact name, or its plural (`function` → `functions`, `class` → `classes`).
fn find_category(name: &str) -> Option<&'static Category> {
    let wanted = name.trim().to_lowercase();
    let plural = format!("{wanted}s");
    let plural_es = format!("{wanted}es");
    CATEGORIES
        .iter()
        .find(|c| c.name == wanted)
        .or_else(|| CATEGORIES.iter().find(|c| c.name == plural))
        .or_else(|| CATEGORIES.iter().find(|c| c.name == plural_es))
}

/// Build the jq query string, or an error response for invalid input.
pub(super) fn build_query(
    args: &SearchCodeArgs,
) -> Result<String, Box<IvaldiResponse<serde_json::Value>>> {
    if let Some(q) = &args.query {
        // User provided a query - needs ".[]" for array iteration unless already included
        return Ok(if q.contains(".[]") {
            q.clone()
        } else {
            format!(".[] | {}", q)
        });
    }
    let Some(cat) = &args.category else {
        return Err(Box::new(IvaldiResponse::from_error(
            IvaldiError::InvalidArgument(
                "Must provide either 'query' (jq) OR 'category' (friendly).".into(),
            ),
        )));
    };
    let Some(category) = find_category(cat) else {
        return Err(Box::new(IvaldiResponse::from_error(
            IvaldiError::InvalidArgument(format!(
                "Unknown category: {}. Categories: {}.",
                cat,
                category_names().join(", ")
            )),
        )));
    };
    let mut q = format!(".[] | {}", category.selector);
    if let Some(pattern) = &args.name_pattern {
        let field = if category.match_content {
            "content"
        } else {
            "name"
        };
        q.push_str(&format!(
            " | select(.{field}? | test(\"{}\"))",
            pattern.replace('"', "\\\"")
        ));
    }
    Ok(q)
}
