//! Regression tests: `rename_symbol` must never rewrite string-literal
//! contents while renaming code sites.
//!
//! The bug: both AST-backed paths used a blind `content.replace(old, new)`,
//! so renaming `helper` turned `"helper in body string"` into
//! `"helper_v2 in body string"`. The fix masks vecq string-literal spans and
//! element trivia (see `mutate/rename_symbol.rs`, "PROTECTED REGIONS").
//! These tests pin the behavior across languages: string literals survive,
//! code sites are renamed, and the result still parses.
//!
//! Known limitations deliberately NOT asserted here (documented in the
//! module): in-body comments are renamed (invisible to vecq); data formats
//! (JSON/TOML/YAML/HTML/Markdown) and parser-less types (HammerLite, e.g.
//! `.ts`) have no string-span protection at all.

use ivaldi_core::mutate::{Mutator, RenameScope, RenameSymbolArgs};
use ivaldi_core::observe::vecq::parse_with_spans_blocking;
use ivaldi_core::undo::Journal;
use std::fs;
use tempfile::TempDir;
use vecq::FileType;

/// Rust: the symbol appears in a definition, a call site, string literals,
/// and a top-level comment — plus `helper_old`, a different symbol sharing
/// the prefix (word-boundary guard).
const RUST_FIXTURE: &str = r##"// comment mentioning helper
pub fn helper(x: u32) -> u32 {
    // inner comment helper
    let s = "helper in body string";
    println!("print helper");
    x + 1
}

pub fn helper_old(x: u32) -> u32 {
    x + 2
}

pub fn caller() -> u32 {
    let y = helper(1);
    let t = "helper mention";
    y + helper_old(2) + t.len() as u32
}
"##;

/// Python: docstring (a string node with a span), plain string, leading
/// comment (element trivia), and an in-body comment (the known hole).
const PYTHON_FIXTURE: &str = r##"# comment mentioning helper
def helper(x):
    """docstring helper"""
    s = "helper in body"
    # inner comment helper
    return s
"##;

/// Go: interpreted and raw string literals are both string nodes.
const GO_FIXTURE: &str = r##"// comment mentioning helper
func helper(x int) int {
    s := "helper str"
    r := `raw helper`
    return x
}

func caller() int {
    return helper(1)
}
"##;

/// Write `fixture` into a fresh sandbox, run `rename_symbol` through the
/// public Mutator facade (the same entry point the MCP server dispatches),
/// and return the renamed file's bytes from disk.
async fn rename_fixture(
    file_name: &str,
    fixture: &str,
    old_name: &str,
    new_name: &str,
    scope: Option<&str>,
    symbol_type: Option<&str>,
) -> String {
    let temp = TempDir::new().expect("tempdir");
    let root = temp.path();
    let journal = Journal::open(root.join(".ivaldi/journal.jsonl")).expect("journal");
    let path = root.join(file_name);
    fs::write(&path, fixture).expect("write fixture");

    let result = Mutator::rename_symbol(
        root,
        RenameSymbolArgs {
            path: file_name.to_string(),
            old_name: old_name.to_string(),
            new_name: new_name.to_string(),
            symbol_type: symbol_type.map(str::to_string),
            scope: scope.map(|s| match s {
                "file" => RenameScope::File,
                "directory" => RenameScope::Directory,
                _ => RenameScope::Project,
            }),
        },
        &journal,
    )
    .await;
    assert!(
        result.is_success(),
        "rename_symbol failed: {:?}",
        result.error
    );
    fs::read_to_string(&path).expect("read renamed file")
}

/// "Syntactically valid" in the strongest sense ivaldi can check without a
/// compiler: the renamed file re-parses with zero syntax errors and still
/// carries the expected function names.
fn assert_still_parses(content: &str, file_type: FileType, expected_functions: &[&str]) {
    let json = parse_with_spans_blocking(content, file_type)
        .unwrap_or_else(|e| panic!("renamed {file_type:?} must re-parse: {e}"));
    assert_eq!(
        json["metadata"]["syntax_errors"].as_u64(),
        Some(0),
        "renamed file reports syntax errors"
    );
    let functions = json["functions"]
        .as_array()
        .unwrap_or_else(|| panic!("no functions in {file_type:?} JSON"));
    for name in expected_functions {
        assert!(
            functions.iter().any(|f| f["name"] == *name),
            "function `{name}` missing after rename"
        );
    }
}

/// Core case (Scalpel): the matched function's own span contains string
/// literals mentioning the symbol. The definition is renamed; the literals
/// inside the span survive byte-for-byte.
#[tokio::test]
async fn rust_scalpel_keeps_string_literals_inside_the_renamed_span() {
    let out = rename_fixture(
        "test.rs",
        RUST_FIXTURE,
        "helper",
        "helper_v2",
        None,
        Some("function"),
    )
    .await;

    // String literals inside the renamed span: untouched.
    assert!(
        out.contains("\"helper in body string\""),
        "string literal inside the span was corrupted:\n{out}"
    );
    assert!(
        out.contains("\"print helper\""),
        "macro string literal inside the span was corrupted:\n{out}"
    );
    // The definition is renamed.
    assert!(
        out.contains("pub fn helper_v2(x: u32) -> u32"),
        "function definition was not renamed:\n{out}"
    );
    // Word-boundary guard: a different symbol sharing the prefix survives.
    assert!(
        out.contains("pub fn helper_old(x: u32) -> u32"),
        "unrelated symbol helper_old was touched:\n{out}"
    );
    // File scope (the default) renames the call site in `caller` too — a
    // definition renamed without its callers is the hazard; the string
    // literal in `caller` still survives.
    assert!(
        out.contains("let y = helper_v2(1);"),
        "call site outside the definition was not renamed:\n{out}"
    );

    assert_still_parses(&out, FileType::Rust, &["helper_v2", "helper_old", "caller"]);
}

/// Core case (Hammer, scope="file"): the whole-file replace must skip
/// string literals AND comment trivia, while renaming every code site —
/// including call sites — and never touching longer identifiers sharing the
/// prefix.
#[tokio::test]
async fn rust_hammer_renames_code_sites_but_not_strings_or_comments() {
    let out = rename_fixture(
        "test.rs",
        RUST_FIXTURE,
        "helper",
        "helper_v2",
        Some("file"),
        None,
    )
    .await;

    // Every string literal survives.
    assert!(
        out.contains("\"helper in body string\""),
        "string literal corrupted:\n{out}"
    );
    assert!(
        out.contains("\"print helper\""),
        "macro string literal corrupted:\n{out}"
    );
    assert!(
        out.contains("\"helper mention\""),
        "string literal corrupted:\n{out}"
    );
    // Top-level comment (element leading trivia) survives.
    assert!(
        out.contains("// comment mentioning helper"),
        "comment trivia was rewritten:\n{out}"
    );
    // Code sites: definition + call site renamed.
    assert!(
        out.contains("pub fn helper_v2(x: u32) -> u32"),
        "definition missed:\n{out}"
    );
    assert!(
        out.contains("let y = helper_v2(1);"),
        "call site missed:\n{out}"
    );
    // Word boundary: helper_old untouched everywhere.
    assert!(
        out.contains("pub fn helper_old(x: u32) -> u32"),
        "helper_old was touched:\n{out}"
    );
    assert!(
        out.contains("helper_old(2)"),
        "helper_old call touched:\n{out}"
    );
    assert!(!out.contains("helper_v2_old"), "boundary leak:\n{out}");

    assert_still_parses(&out, FileType::Rust, &["helper_v2", "helper_old", "caller"]);
}

/// Python (Scalpel): docstrings and plain strings are string nodes with
/// spans; the def is renamed, the literals survive.
#[tokio::test]
async fn python_scalpel_keeps_docstring_and_plain_strings() {
    let out = rename_fixture(
        "test.py",
        PYTHON_FIXTURE,
        "helper",
        "helper_v2",
        None,
        Some("function"),
    )
    .await;

    assert!(
        out.contains("\"\"\"docstring helper\"\"\""),
        "docstring corrupted:\n{out}"
    );
    assert!(
        out.contains("s = \"helper in body\""),
        "string literal corrupted:\n{out}"
    );
    assert!(
        out.contains("def helper_v2(x):"),
        "function definition was not renamed:\n{out}"
    );
    // Leading comment is element trivia, outside the span: untouched.
    assert!(
        out.contains("# comment mentioning helper"),
        "comment was touched:\n{out}"
    );

    assert_still_parses(&out, FileType::Python, &["helper_v2"]);
}

/// Python (Hammer): same guarantees file-wide.
#[tokio::test]
async fn python_hammer_renames_def_but_not_strings_or_comments() {
    let out = rename_fixture(
        "test.py",
        PYTHON_FIXTURE,
        "helper",
        "helper_v2",
        Some("file"),
        None,
    )
    .await;

    assert!(
        out.contains("\"\"\"docstring helper\"\"\""),
        "docstring corrupted:\n{out}"
    );
    assert!(
        out.contains("s = \"helper in body\""),
        "string literal corrupted:\n{out}"
    );
    assert!(
        out.contains("def helper_v2(x):"),
        "function definition was not renamed:\n{out}"
    );
    assert!(
        out.contains("# comment mentioning helper"),
        "trivia comment was rewritten:\n{out}"
    );

    assert_still_parses(&out, FileType::Python, &["helper_v2"]);
}

/// Go (Scalpel): interpreted and raw string literals are both string nodes;
/// the func is renamed, both literals survive.
#[tokio::test]
async fn go_scalpel_keeps_interpreted_and_raw_strings() {
    let out = rename_fixture(
        "main.go",
        GO_FIXTURE,
        "helper",
        "helper_v2",
        None,
        Some("function"),
    )
    .await;

    assert!(
        out.contains("s := \"helper str\""),
        "interpreted string corrupted:\n{out}"
    );
    assert!(
        out.contains("r := `raw helper`"),
        "raw string corrupted:\n{out}"
    );
    assert!(
        out.contains("func helper_v2(x int) int"),
        "function definition was not renamed:\n{out}"
    );

    assert_still_parses(&out, FileType::Go, &["helper_v2", "caller"]);
}
