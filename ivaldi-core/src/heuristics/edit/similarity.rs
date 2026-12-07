//! Name-similarity and disambiguation helpers for edit failure context.

use super::{MatchInfo, SimilarName};

/// Calculate Levenshtein distance between two strings
pub fn levenshtein_distance(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let a_len = a_chars.len();
    let b_len = b_chars.len();

    if a_len == 0 {
        return b_len;
    }
    if b_len == 0 {
        return a_len;
    }

    let mut matrix = vec![vec![0usize; b_len + 1]; a_len + 1];

    // Initialize first row and column
    for (i, row) in matrix.iter_mut().enumerate().take(a_len + 1) {
        row[0] = i;
    }
    for (j, val) in matrix[0].iter_mut().enumerate().take(b_len + 1) {
        *val = j;
    }

    // Fill the matrix
    for i in 1..=a_len {
        for j in 1..=b_len {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            matrix[i][j] = (matrix[i - 1][j] + 1)
                .min(matrix[i][j - 1] + 1)
                .min(matrix[i - 1][j - 1] + cost);
        }
    }

    matrix[a_len][b_len]
}

/// Find similar names from a list
pub fn find_similar_names(
    target: &str,
    candidates: &[(&str, &str)],
    max_distance: usize,
) -> Vec<SimilarName> {
    let target_lower = target.to_lowercase();
    let mut similar: Vec<SimilarName> = candidates
        .iter()
        .map(|(name, category)| {
            let distance = levenshtein_distance(&target_lower, &name.to_lowercase());
            SimilarName {
                name: name.to_string(),
                distance,
                category: category.to_string(),
            }
        })
        .filter(|s| s.distance <= max_distance && s.distance > 0)
        .collect();

    similar.sort_by_key(|s| s.distance);
    similar.truncate(5);
    similar
}

/// Extract the target name from a query like `.functions[] | select(.name == "foo")`
pub fn extract_target_name_from_query(query: &str) -> Option<String> {
    // Look for patterns like: .name == "foo" or .name == 'foo'
    let patterns = [
        r#".name == "([^"]+)""#,
        r#".name == '([^']+)'"#,
        r#"select\(.name == "([^"]+)"\)"#,
        r#"select\(.name == '([^']+)'\)"#,
        r#"\.name == "([^"]+)""#,
    ];

    for pattern in patterns {
        if let Some(m) = regex::Regex::new(pattern)
            .ok()
            .and_then(|re| re.captures(query))
            .and_then(|caps| caps.get(1))
        {
            return Some(m.as_str().to_string());
        }
    }
    None
}

/// Generate disambiguation hints based on matches
pub fn generate_disambiguation_hints(matches: &[MatchInfo], query: &str) -> Vec<String> {
    let mut hints = Vec::new();

    // Check if matches have different parents
    let parents: Vec<&str> = matches.iter().filter_map(|m| m.parent.as_deref()).collect();
    if parents.len() > 1 {
        hints.push(format!(
            "Add parent filter: select(.parent == \"{}\")",
            parents[0]
        ));
    }

    // Check if matches have different line ranges (suggest specific line)
    if matches.len() >= 2 {
        let first = &matches[0];
        hints.push(format!(
            "Use line range: from_line={}, to_line={}",
            first.line_start, first.line_end
        ));
    }

    // Check if we can suggest a more specific name match
    let names: Vec<&str> = matches.iter().map(|m| m.name.as_str()).collect();
    if names.iter().collect::<std::collections::HashSet<_>>().len() > 1 {
        hints.push(format!(
            "Be more specific with name: select(.name == \"{}\")",
            names[0]
        ));
    }

    // If query doesn't have .name selector, suggest adding one
    if !query.contains(".name") && !matches.is_empty() {
        hints.push(format!(
            "Add name filter: select(.name == \"{}\")",
            matches[0].name
        ));
    }

    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_levenshtein_distance() {
        assert_eq!(levenshtein_distance("foo", "foo"), 0);
        assert_eq!(levenshtein_distance("foo", "bar"), 3);
        assert_eq!(levenshtein_distance("foo", "foobar"), 3);
        assert_eq!(levenshtein_distance("process", "procces"), 2);
        assert_eq!(levenshtein_distance("", "abc"), 3);
    }

    #[test]
    fn test_extract_target_name() {
        assert_eq!(
            extract_target_name_from_query(r#".functions[] | select(.name == "main")"#),
            Some("main".to_string())
        );
        assert_eq!(
            extract_target_name_from_query(r#".functions[] | select(.name == 'process')"#),
            Some("process".to_string())
        );
        assert_eq!(extract_target_name_from_query(".functions[]"), None);
    }

    #[test]
    fn test_find_similar_names() {
        let candidates = vec![
            ("process_input", "function"),
            ("process_output", "function"),
            ("main", "function"),
        ];

        let similar = find_similar_names("proccess_input", &candidates, 5);
        assert!(!similar.is_empty());
        assert_eq!(similar[0].name, "process_input");
        assert!(similar[0].distance <= 2);
    }
}
