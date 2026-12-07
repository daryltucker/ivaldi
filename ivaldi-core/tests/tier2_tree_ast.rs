use ivaldi_core::observe::analyze::{AnalyzeDirArgs, Analyzer};
use std::fs;
use tempfile::TempDir;

#[test]
fn tier2_tree_ast_with_ast_true() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    // Create fixture: root/src/main.rs with one function
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"hello\"); }\n",
    )
    .unwrap();
    fs::write(root.join("README.md"), "# Title\n").unwrap();

    let args = AnalyzeDirArgs {
        path: root.to_path_buf(),
        max_depth: 5,
        respect_agentignore: false,
        with_ast: true,
        enable_usages: false,
    };
    let resp = Analyzer::analyze_dir(args);
    assert!(
        !resp.is_error,
        "analyze_dir should succeed: {:?}",
        resp.error
    );
    let analysis = resp.content.unwrap();

    // File counts must remain correct (dirs_first sort etc. unchanged)
    // root contains src/ + README.md + src/main.rs => 2 files; dir_count
    // counts SUBDIRECTORIES below the analyzed root only(the root
    // itself is not counted), so this fixture has exactly 1 (src/).
    assert!(
        analysis.file_count >= 2,
        "file_count should be >=2, got {}",
        analysis.file_count
    );
    assert_eq!(
        analysis.dir_count, 1,
        "dir_count should be 1 (only src/; root excluded), got {}",
        analysis.dir_count
    );
    assert!(analysis.extensions.contains_key("rs") || analysis.extensions.contains_key("md"));

    // Find leaf src/main.rs node and check ast
    fn find_node<'a>(
        node: &'a ivaldi_core::observe::analyze::FileNode,
        name: &str,
    ) -> Option<&'a ivaldi_core::observe::analyze::FileNode> {
        if node.name == name && !node.is_dir {
            return Some(node);
        }
        if let Some(children) = &node.children {
            for c in children {
                if let Some(found) = find_node(c, name) {
                    return Some(found);
                }
            }
        }
        None
    }
    let main_rs = find_node(&analysis.structure, "main.rs").expect("main.rs should be in tree");
    let ast = main_rs
        .ast
        .as_ref()
        .expect("ast should be Some with with_ast:true");
    assert_eq!(ast.functions, 1, "functions should be 1 for fixture");
    assert_eq!(ast.lines, 1, "lines should be 1");
    // Also ensure dirs have no ast
    assert!(analysis.structure.ast.is_none(), "dir ast should be None");
}

#[test]
fn tier2_tree_ast_without_ast_compat() {
    let dir = TempDir::new().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();

    let args = AnalyzeDirArgs {
        path: root.to_path_buf(),
        max_depth: 5,
        respect_agentignore: true,
        with_ast: false,
        enable_usages: false,
    };
    let resp = Analyzer::analyze_dir(args);
    assert!(!resp.is_error);
    let analysis = resp.content.unwrap();
    // with_ast false -> all leaves ast None
    fn check_no_ast(node: &ivaldi_core::observe::analyze::FileNode) {
        if !node.is_dir {
            assert!(
                node.ast.is_none(),
                "ast should be None when with_ast:false for {}",
                node.name
            );
        }
        if let Some(children) = &node.children {
            for c in children {
                check_no_ast(c);
            }
        }
    }
    check_no_ast(&analysis.structure);
}
