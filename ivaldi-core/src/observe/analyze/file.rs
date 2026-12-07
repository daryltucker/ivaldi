//! analyze_file: vecq-backed single-file analysis with a regex fallback
//! ONLY for unsupported file types (never for supported languages).

use super::summary::{
    AstCounts, VARIABLE_KEYS, complexity_score, count_keys, effective_content_limit, indent_level,
    is_pub, is_undocumented, todos_from_trivia,
};
use super::{AnalyzeFileArgs, AstSummary, FileAnalysis};
use crate::IvaldiResponse;
use crate::observe::vecq::{block_on, callee_names, parse_with_spans_opts};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::Path;
use vecq::FileType;

/// Keep every list an agent sees bounded.
const MAX_LISTED: usize = 50;

/// How the language spells a function definition. The symbol list is read
/// by an agent about to `edit_file --query` the element; `fn alpha` on a
/// Python file is Rust's word for someone else's code.
fn function_keyword(ftype: FileType) -> &'static str {
    match ftype {
        FileType::Python => "def",
        FileType::Go => "func",
        FileType::JavaScript => "function",
        FileType::Bash => "function",
        _ => "fn",
    }
}

pub(super) fn analyze_file(args: AnalyzeFileArgs) -> IvaldiResponse<FileAnalysis> {
    use crate::error::IvaldiError;
    let path = args.path.clone();
    if !path.exists() || !path.is_file() {
        return IvaldiResponse::from_error(IvaldiError::FileNotFound(path));
    }
    let metadata = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };
    if metadata.len() > 10 * 1024 * 1024 {
        return IvaldiResponse::from_error(IvaldiError::Internal("File > 10MB".into()));
    }
    let ftype = FileType::from_path(&path);
    if ftype == FileType::Unknown {
        return analyze_file_fallback(&path, metadata.len(), args.limit);
    }
    analyze_file_with_vecq(&path, metadata.len(), args.limit, args.enable_usages)
}

fn analyze_file_fallback(
    path: &Path,
    size_bytes: u64,
    limit: usize,
) -> IvaldiResponse<FileAnalysis> {
    use crate::error::IvaldiError;
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };
    let reader = BufReader::new(file);
    let mut lines_count = 0;
    let mut todos = Vec::new();
    let mut complexity_score = 0;
    let fallback_todo =
        regex::Regex::new(r"(TODO|FIXME|XXX):?\s*(.*)").expect("static regex is valid");
    for line in reader.lines().map_while(Result::ok) {
        lines_count += 1;
        complexity_score += indent_level(&line);
        if line.len() > 80 {
            complexity_score += 1;
        }
        if let Some(cap) = fallback_todo.captures(&line) {
            todos.push(format!("{}: {}", &cap[1], &cap[2]));
        }
    }
    let mut truncated = BTreeMap::new();
    truncate_listed("todos", &mut todos, &mut truncated);
    let analysis = FileAnalysis {
        path: path.to_path_buf(),
        lines: lines_count,
        size_bytes,
        complexity_score,
        symbols: Vec::new(),
        dependencies: Vec::new(),
        todos,
        truncated,
        ast: None,
    };
    bounded(analysis, limit)
}

fn analyze_file_with_vecq(
    path: &Path,
    size_bytes: u64,
    limit: usize,
    enable_usages: bool,
) -> IvaldiResponse<FileAnalysis> {
    use crate::error::IvaldiError;
    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };
    let ftype = FileType::from_path(path);
    let json = match block_on(parse_with_spans_opts(&content, ftype, enable_usages)) {
        Ok(Ok(j)) => j,
        Ok(Err(e)) => {
            if e.to_string().contains("Unsupported") {
                return analyze_file_fallback(path, size_bytes, limit);
            }
            return IvaldiResponse::error("parse_error", e.to_string());
        }
        Err(e) => return IvaldiResponse::error("runtime_error", e),
    };
    let lines = content.lines().count();
    let complexity_score = complexity_score(&content);
    let (symbols, dependencies, counts) = project(&json, ftype);
    let mut todos = todos_from_trivia(&json);
    let mut symbols = symbols;
    let mut dependencies = dependencies;
    let mut truncated = BTreeMap::new();
    truncate_listed("symbols", &mut symbols, &mut truncated);
    truncate_listed("dependencies", &mut dependencies, &mut truncated);
    truncate_listed("todos", &mut todos, &mut truncated);
    let ast = AstSummary {
        functions: counts.functions,
        structs: counts.structs,
        enums: counts.enums,
        traits: counts.traits,
        classes: counts.classes,
        imports: counts.imports,
        variables: counts.variables,
        pub_undocumented: counts.pub_undocumented,
        todos: counts.todos,
        lines,
        complexity: complexity_score,
        headers: count_keys(&json, &["headers"]),
        list_items: count_keys(&json, &["list_items"]),
        code_blocks: count_keys(&json, &["code_blocks"]),
        tables: count_keys(&json, &["tables"]),
        paragraphs: count_keys(&json, &["paragraphs"]),
    };
    let analysis = FileAnalysis {
        path: path.to_path_buf(),
        lines,
        size_bytes,
        complexity_score,
        symbols,
        dependencies,
        todos,
        truncated,
        ast: Some(ast),
    };
    bounded(analysis, limit)
}

/// Symbols, dependencies and counts from the element document. Every key
/// read here is one vecq emits ( the old `comments`,
/// `code_blocks[].language` reads were dead).
fn project(json: &serde_json::Value, ftype: FileType) -> (Vec<String>, Vec<String>, AstCounts) {
    let mut symbols: Vec<String> = Vec::new();
    let mut dependencies: Vec<String> = Vec::new();
    let mut counts = AstCounts::default();
    let arr = |key: &str| -> &[serde_json::Value] {
        json.get(key)
            .and_then(|v| v.as_array())
            .map(|a| a.as_slice())
            .unwrap_or(&[])
    };
    let named = |prefix: &str, nodes: &[serde_json::Value], symbols: &mut Vec<String>| {
        for n in nodes {
            if let Some(name) = n.get("name").and_then(|v| v.as_str()) {
                symbols.push(format!("{} {}", prefix, name));
            }
        }
    };
    for (key, prefix) in [
        ("functions", function_keyword(ftype)),
        ("structs", "struct"),
        ("enums", "enum"),
        ("traits", "trait"),
        ("classes", "class"),
    ] {
        let nodes = arr(key);
        match key {
            "functions" => counts.functions = nodes.len(),
            "structs" => counts.structs = nodes.len(),
            "enums" => counts.enums = nodes.len(),
            "traits" => counts.traits = nodes.len(),
            _ => counts.classes = nodes.len(),
        }
        named(prefix, nodes, &mut symbols);
        counts.pub_undocumented += nodes
            .iter()
            .filter(|n| is_pub(n) && is_undocumented(n))
            .count();
    }
    for im in arr("implementations") {
        if let Some(name) = im.get("name").and_then(|v| v.as_str()) {
            symbols.push(format!("impl {}", name));
        } else if let Some(c) = im.get("content").and_then(|v| v.as_str()) {
            let sn: String = c.lines().next().unwrap_or("").chars().take(60).collect();
            symbols.push(format!("impl {}", sn));
        }
    }
    for key in VARIABLE_KEYS {
        named("var", arr(key), &mut symbols);
    }
    counts.variables = count_keys(json, &VARIABLE_KEYS);
    // The module scope: what runs outside every function (vecq's `calls[]`
    // per scope and `references_in`).
    if let Some(module) = json.get("module").filter(|m| m.is_object()) {
        let callees = callee_names(module);
        if !callees.is_empty() {
            symbols.push(format!("module scope calls {}", callees.join(", ")));
        }
    }
    for b in arr("blocks") {
        if let Some(kind) = b.pointer("/attributes/kind").and_then(|v| v.as_str()) {
            symbols.push(format!("block {}", kind));
        }
    }
    let imports = arr("imports");
    counts.imports = imports.len();
    for imp in imports {
        let dep = imp
            .get("content")
            .and_then(|v| v.as_str())
            .or_else(|| imp.get("name").and_then(|v| v.as_str()))
            .unwrap_or("");
        if !dep.is_empty() {
            dependencies.push(dep.trim().to_string());
        }
    }
    // Markdown headers and list items are listed exactly as written: vecq's
    // `content` already carries the marker (`## Tasks`, `- [ ] Ship it`), so
    // prefixing one again rendered `# ## Tasks`. Only the
    // first line is shown; a multi-line item is addressed by it.
    for key in ["headers", "list_items"] {
        for element in arr(key) {
            if let Some(c) = element.get("content").and_then(|v| v.as_str()) {
                let first = c.lines().next().unwrap_or("").trim_end();
                if !first.is_empty() {
                    symbols.push(first.to_string());
                }
            }
        }
    }
    for cb in arr("code_blocks") {
        match cb.pointer("/attributes/language").and_then(|v| v.as_str()) {
            Some(l) if !l.is_empty() => symbols.push(format!("```{}", l)),
            _ => symbols.push("```".to_string()),
        }
    }
    for _ in arr("tables") {
        symbols.push("table".to_string());
    }
    counts.todos = todos_from_trivia(json).len();
    (symbols, dependencies, counts)
}

/// Cap a list at `MAX_LISTED` and record the cut under `name` with the full
/// size. A marker string inside the list used to say "... (truncated)";
/// an agent iterating the list then met a symbol that was not one.
fn truncate_listed(name: &str, list: &mut Vec<String>, truncated: &mut BTreeMap<String, usize>) {
    if list.len() > MAX_LISTED {
        truncated.insert(name.to_string(), list.len());
        list.truncate(MAX_LISTED);
    }
}

fn bounded(analysis: FileAnalysis, limit: usize) -> IvaldiResponse<FileAnalysis> {
    let serialized = serde_json::to_string(&analysis).unwrap_or_default();
    let effective_limit = effective_content_limit(limit, serialized.len());
    if serialized.len() > effective_limit {
        return IvaldiResponse::error(
            "content_too_large",
            format!(
                "Analysis size {} exceeds limit {}",
                serialized.len(),
                effective_limit
            ),
        );
    }
    let cut: Vec<String> = analysis
        .truncated
        .iter()
        .map(|(name, total)| format!("{name} ({MAX_LISTED} of {total})"))
        .collect();
    let response = IvaldiResponse::success(analysis);
    if cut.is_empty() {
        response
    } else {
        response.with_advisory(crate::AdvisoryMessage::tool_info(format!(
            "Lists capped at {MAX_LISTED} entries: {}. The counts in `ast` are complete; use read_file --query or search_code to list the rest.",
            cut.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze(path: &Path) -> FileAnalysis {
        let r = analyze_file(AnalyzeFileArgs {
            path: path.to_path_buf(),
            limit: 0,
            enable_usages: false,
            with_ast: false,
        });
        assert!(!r.is_error, "{:?}", r.error);
        r.content.unwrap()
    }

    #[test]
    fn todos_are_counted_from_element_trivia() {
        let dir = tempfile::tempdir().unwrap();
        let rs = dir.path().join("t.rs");
        std::fs::write(
            &rs,
            "// TODO: first\nfn alpha() {\n    1\n}\n\n// FIXME: second\nfn beta() {}\n",
        )
        .unwrap();
        let a = analyze(&rs);
        assert_eq!(a.todos, vec!["// TODO: first", "// FIXME: second"]);
        assert_eq!(a.ast.unwrap().todos, 2);
    }

    #[test]
    fn python_variables_and_module_scope_are_surfaced() {
        let dir = tempfile::tempdir().unwrap();
        let py = dir.path().join("m.py");
        std::fs::write(
            &py,
            "X = 5\n\ndef alpha():\n    return X\n\nif __name__ == \"__main__\":\n    alpha()\n",
        )
        .unwrap();
        let a = analyze(&py);
        assert_eq!(a.ast.as_ref().unwrap().variables, 1);
        assert!(a.symbols.contains(&"var X".to_string()), "{:?}", a.symbols);
        assert!(
            a.symbols.iter().any(|s| s == "module scope calls alpha"),
            "{:?}",
            a.symbols
        );
        assert!(
            a.symbols.iter().any(|s| s == "block if_statement"),
            "{:?}",
            a.symbols
        );
    }

    #[test]
    fn markdown_code_block_language_is_read_from_attributes() {
        let dir = tempfile::tempdir().unwrap();
        let md = dir.path().join("d.md");
        std::fs::write(&md, "# T\n\n```rust\nfn x() {}\n```\n").unwrap();
        let a = analyze(&md);
        assert!(
            a.symbols.contains(&"```rust".to_string()),
            "{:?}",
            a.symbols
        );
    }
}
