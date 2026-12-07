//! Tier 1: Markdown sections as addresses: an agent names "the list under
//! Title/Tasks" by heading path and never by line number — for
//! toggle_checkbox, append_to_section, edit_file, read_file and search_code —
//! and a path that is not in the file is refused with the paths that are.
//!
//! **TRUTH**: an agent names "the list under Title/Tasks" by heading path
//! and never by line number — for toggle_checkbox, append_to_section,
//! edit_file, read_file and search_code — and a path that is not in the
//! file is refused with the paths that are.

use ivaldi_core::mutate::{
    AppendToSectionArgs, CheckboxState, EditFileArgs, InsertPosition, Mutator, SectionSelector,
    ToggleCheckboxArgs, WriteFileArgs,
};
use ivaldi_core::observe::{FsObserver, Observer, ReadFileArgs, SearchCodeArgs, search_code};
use ivaldi_core::undo::Journal;
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

/// Two sections carry an item with the same text: text alone is ambiguous,
/// the section path is not.
const MD: &str = "# Title\n\nIntro paragraph.\n\n## Tasks\n\n- [ ] first item\n- [x] second item\n\n## Later\n\n- [ ] second item\n\nTrailing paragraph.\n";

fn setup(dir: &tempfile::TempDir) -> (PathBuf, Journal) {
    let path = dir.path().join("plan.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    Mutator::write_file(
        dir.path(),
        WriteFileArgs {
            path: path.clone(),
            content: MD.to_string(),
            overwrite: true,
            append: false,
        },
        &journal,
    );
    (path, journal)
}

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn toggle_by_section_and_text_disambiguates_identical_items() {
    let dir = tempdir().unwrap();
    let (file, journal) = setup(&dir);
    let ambiguous = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: file.clone(),
            pattern: "second item".into(),
            state: CheckboxState::Toggle,
            section: None,
        },
        &journal,
    )
    .await;
    assert!(ambiguous.is_error, "two items carry the text");
    assert!(format!("{:?}", ambiguous.advisory).contains("section"));

    let r = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: file.clone(),
            pattern: "second item".into(),
            state: CheckboxState::Toggle,
            section: Some(path(&["Title", "Tasks"])),
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        MD.replacen("- [x] second item", "- [ ] second item", 1)
    );
    assert_eq!(
        r.content.unwrap().matched_checkbox.section,
        path(&["Title", "Tasks"])
    );
}

#[tokio::test]
async fn append_by_path_lands_at_the_end_of_the_section() {
    let dir = tempdir().unwrap();
    let (file, journal) = setup(&dir);
    let r = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: file.clone(),
            section: SectionSelector::Path(path(&["Title", "Tasks"])),
            content: "- [ ] third item".into(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# Title\n\nIntro paragraph.\n\n## Tasks\n\n- [ ] first item\n- [x] second item\n- [ ] third item\n\n## Later\n\n- [ ] second item\n\nTrailing paragraph.\n"
    );
    let r = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: file.clone(),
            section: "## Later".into(),
            content: "- [ ] at the start".into(),
            position: InsertPosition::Start,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("## Later\n\n- [ ] at the start\n- [ ] second item\n"),
        "{}",
        fs::read_to_string(&file).unwrap()
    );
}

#[tokio::test]
async fn missing_section_is_refused_with_the_real_paths() {
    let dir = tempdir().unwrap();
    let (file, journal) = setup(&dir);
    let r = Mutator::append_to_section(
        dir.path(),
        AppendToSectionArgs {
            path: file.clone(),
            section: SectionSelector::Path(path(&["Title", "Nope"])),
            content: "x".into(),
            position: InsertPosition::End,
        },
        &journal,
    )
    .await;
    assert!(r.is_error);
    let text = format!("{:?}{:?}", r.error, r.advisory);
    assert!(
        text.contains("Title > Tasks") && text.contains("Title > Later"),
        "{text}"
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), MD);
}

#[tokio::test]
async fn edit_file_query_scoped_by_section() {
    let dir = tempdir().unwrap();
    let (file, journal) = setup(&dir);
    let r = Mutator::edit_file(
        dir.path(),
        EditFileArgs {
            path: file.clone(),
            replacement: "- [ ] second item (later)".into(),
            query: Some(".list_items[] | select(.content | test(\"second\"))".into()),
            section: Some(path(&["Title", "Later"])),
            anchor: None,
            grep: None,
            from_line: None,
            to_line: None,
            preview: false,
        },
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        MD.replace(
            "## Later\n\n- [ ] second item",
            "## Later\n\n- [ ] second item (later)"
        )
    );
}

#[test]
fn read_file_section_alone_returns_the_section_text() {
    let dir = tempdir().unwrap();
    let (file, _) = setup(&dir);
    let r = FsObserver::read_file(ReadFileArgs {
        path: file.clone(),
        section: Some(path(&["Title", "Tasks"])),
        ..Default::default()
    });
    assert!(!r.is_error, "{:?}", r.error);
    // Ends after the list's own newline; the blank line belongs to `## Later`.
    assert_eq!(
        r.content.unwrap().content,
        "## Tasks\n\n- [ ] first item\n- [x] second item\n"
    );
    let r = FsObserver::read_file(ReadFileArgs {
        path: file.clone(),
        query: Some(".list_items[]".into()),
        section: Some(path(&["Title", "Later"])),
        ..Default::default()
    });
    assert_eq!(r.content.unwrap().content, "- [ ] second item");
    let r = FsObserver::read_file(ReadFileArgs {
        path: file,
        section: Some(path(&["Nope"])),
        ..Default::default()
    });
    assert!(r.is_error);
    assert!(format!("{:?}", r.error).contains("Title > Tasks"));
}

#[tokio::test]
async fn search_code_section_filter_counts_only_that_section() {
    let dir = tempdir().unwrap();
    let (file, _) = setup(&dir);
    let r = search_code(SearchCodeArgs {
        path: file,
        query: None,
        category: Some("list_items".into()),
        name_pattern: None,
        section: Some(path(&["Title", "Tasks"])),
        language: None,
        depth: 1,
        pattern: None,
        respect_agentignore: false,
        enable_gitignore: false,
        limit: 0,
        offset: 0,
    })
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    assert_eq!(r.content.unwrap().as_array().unwrap().len(), 2);
}

/// "add X to the end of the list" is List[A, B, C, X] — the section's OWN
/// content, never the last subsection's. A subsection is addressed by its own
/// path.
#[tokio::test]
async fn append_at_end_lands_in_the_sections_own_content_not_its_last_subsection() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("tasks.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(
        &file,
        "# Project\n\n## Frontend\n\n- [ ] Write docs\n- [x] Add tests\n\n### Styling\n\n- [ ] Pick a palette\n\n## Notes\n\nText.\n",
    )
    .unwrap();
    let append = |section: &[&str], item: &str| AppendToSectionArgs {
        path: file.clone(),
        section: SectionSelector::Path(path(section)),
        content: item.into(),
        position: InsertPosition::End,
    };

    let r = Mutator::append_to_section(
        dir.path(),
        append(&["Project", "Frontend"], "- [ ] Dark mode"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);
    let r = Mutator::append_to_section(
        dir.path(),
        append(&["Project", "Frontend", "Styling"], "- [ ] Fonts"),
        &journal,
    )
    .await;
    assert!(!r.is_error, "{:?}", r.error);

    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "# Project\n\n## Frontend\n\n- [ ] Write docs\n- [x] Add tests\n- [ ] Dark mode\n\n### Styling\n\n- [ ] Pick a palette\n- [ ] Fonts\n\n## Notes\n\nText.\n"
    );
}

/// A toggle scoped to the wrong section refused with a suggestion naming
/// only `line 17`. The retry needs the item's section path — the address,
/// not a line.
#[tokio::test]
async fn toggle_near_miss_suggests_the_items_section_path() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("tasks.md");
    let journal = Journal::open(dir.path().join("journal.jsonl")).unwrap();
    fs::write(
        &file,
        "# Project\n\n## Frontend\n\n- [ ] Write docs\n\n### Styling\n\n- [ ] Pick a palette\n",
    )
    .unwrap();
    let r = Mutator::toggle_checkbox(
        dir.path(),
        ToggleCheckboxArgs {
            path: file.clone(),
            pattern: "Pick a palette".into(),
            state: CheckboxState::Toggle,
            section: Some(path(&["Project", "Frontend"])),
        },
        &journal,
    )
    .await;
    assert!(r.is_error);
    let advice = r
        .advisory
        .iter()
        .map(|a| a.content.clone())
        .find(|c| c.get("suggestions").is_some())
        .expect("suggestions");
    let first = &advice["suggestions"][0];
    assert_eq!(first["content"], "- [ ] Pick a palette", "{advice}");
    assert_eq!(
        first["section"],
        serde_json::json!(["Project", "Frontend", "Styling"]),
        "{advice}"
    );
}
