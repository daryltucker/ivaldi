use ivaldi_core::list::{FsLister, ListDirArgs, Lister};
use ivaldi_core::mutate::{Mutator, WriteFileArgs};
use ivaldi_core::session::PathScope;
use ivaldi_core::undo::{Journal, Undoer};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

#[test]
fn test_simulation_scaffolding_workflow() {
    // 1. Start in empty directory
    let temp = TempDir::new().unwrap();
    let root = temp.path();
    let journal = Journal::open(root.join(".ivaldi/journal.jsonl")).unwrap(); // Explicit .ivaldi location

    // 2. Agent decides to create a Rust project
    // Create Cargo.toml
    let cargo_toml = root.join("Cargo.toml");
    let args_toml = WriteFileArgs {
        path: cargo_toml.clone(),
        content: "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n".to_string(),
        overwrite: false,
        append: false,
    };
    assert!(Mutator::write_file(root, args_toml, &journal).is_success());

    // Create src/main.rs (implicitly creates src dir?)
    // write_file logic: "fs::create_dir_all(parent)" -> Yes.
    let main_rs = root.join("src/main.rs");
    let args_main = WriteFileArgs {
        path: main_rs.clone(),
        content: "fn main() { println!(\"Hello\"); }".to_string(),
        overwrite: false,
        append: false,
    };
    assert!(Mutator::write_file(root, args_main, &journal).is_success());

    // 3. Working from inside src/: the project is where the agent was opened
    // (no upward discovery), and its Cargo.toml is `../Cargo.toml`,
    // inside the ceiling. A path past the project root is refused.
    let src_dir = root.join("src");
    let scope = PathScope::new(&src_dir, root, None);
    let resolved = scope.resolve(Path::new("../Cargo.toml")).unwrap();
    assert_eq!(
        fs::canonicalize(resolved).unwrap(),
        fs::canonicalize(&cargo_toml).unwrap(),
        "../Cargo.toml from src/ is the project's manifest"
    );
    assert_eq!(
        scope
            .resolve(Path::new("../../outside.txt"))
            .unwrap_err()
            .code(),
        "outside_root"
    );

    // 4. Verify Directory Listing
    let list_args = ListDirArgs {
        path: root.to_path_buf(),
        sort: true,
        show_hidden: false, // Default hides .ivaldi
        enable_gitignore: false,
        respect_agentignore: true,
    };
    let entries = FsLister::list_dir(list_args).content.unwrap();

    // Expect: Cargo.toml, src
    assert!(entries.iter().any(|e| e.name == "Cargo.toml"));
    assert!(entries.iter().any(|e| e.name == "src" && e.is_dir));
    assert!(!entries.iter().any(|e| e.name == ".ivaldi")); // Hidden

    // 5. Undo Scaffolding
    // Undo main.rs
    assert!(Undoer::undo_last(root, &journal).is_success());
    assert!(!main_rs.exists());
    assert!(src_dir.exists()); // Dir probably stays empty? logic doesn't rmdir parents.

    // Undo Cargo.toml
    assert!(Undoer::undo_last(root, &journal).is_success());
    assert!(!cargo_toml.exists());
}
