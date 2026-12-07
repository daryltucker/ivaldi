//! search_code tests, split by concern: `limits` (IVALDI_MAX_CONTENT, limit,
//! offset, friendly/power modes) and `categories` (every friendly category
//! returns what a fixture contains; the category list matches the public docs).

mod categories;
mod limits;
mod shape;

use super::*;

/// Friendly-mode args over one path.
pub(super) fn friendly(path: std::path::PathBuf, category: &str) -> SearchCodeArgs {
    SearchCodeArgs {
        path,
        query: None,
        category: Some(category.to_string()),
        name_pattern: None,
        section: None,
        language: None,
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    }
}
