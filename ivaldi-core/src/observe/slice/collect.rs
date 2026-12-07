//! The single walk + single parse that feeds every lens.

use super::SliceCodebaseArgs;
use crate::observe::vecq::parse_with_spans_opts;
use crate::util;
use ignore::WalkBuilder;
use std::path::{Path, PathBuf};
use vecq::FileType;

/// Why a file has `ast: null`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipReason {
    Unsupported,
    FileTooLarge,
    ReadError,
    ParseError,
}

impl SkipReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            SkipReason::Unsupported => "unsupported",
            SkipReason::FileTooLarge => "file_too_large",
            SkipReason::ReadError => "read_error",
            SkipReason::ParseError => "parse_error",
        }
    }
}

pub struct CollectedFile {
    /// Path relative to the slice root (display form used in every lens element).
    pub rel_path: String,
    pub size: u64,
    /// Depth below the slice root (1 = direct child).
    pub depth: usize,
    pub language: Option<String>,
    pub content: Option<String>,
    /// vecq JSON document — parsed exactly once, projected by every lens.
    pub json: Option<serde_json::Value>,
    pub skip_reason: Option<SkipReason>,
}

pub struct CollectedDir {
    pub rel_path: String,
}

pub struct Collection {
    pub files: Vec<CollectedFile>,
    pub dirs: Vec<CollectedDir>,
    pub scanned_files: usize,
}

impl Collection {
    pub fn parsed_count(&self) -> usize {
        self.files.iter().filter(|f| f.json.is_some()).count()
    }
    pub fn skipped_count(&self) -> usize {
        self.files.iter().filter(|f| f.json.is_none()).count()
    }
}

const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;

fn rel_display(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .to_string()
}

/// A file the walk found: path, size, depth below the root.
pub type WalkedFile = (PathBuf, u64, usize);

/// The one walk contract shared by every lens and by `trace_symbol`:
/// gitignore off, hidden skipped, `.agentignore` respected by default,
/// capped depth. A single file root yields that file at depth 1.
pub fn walk(
    root: &Path,
    depth: usize,
    respect_agentignore: bool,
) -> (Vec<WalkedFile>, Vec<CollectedDir>) {
    walk_with_gitignore(root, depth, respect_agentignore, false)
}

/// `walk`, with `.gitignore` (and `.ignore`) applied when the caller opted in
/// (`enable_gitignore`, as on find_files / list_dir / search_code).
pub fn walk_with_gitignore(
    root: &Path,
    depth: usize,
    respect_agentignore: bool,
    gitignore: bool,
) -> (Vec<WalkedFile>, Vec<CollectedDir>) {
    let mut dirs: Vec<CollectedDir> = Vec::new();
    let mut targets: Vec<WalkedFile> = Vec::new();
    if root.is_file() {
        let size = std::fs::metadata(root).map(|m| m.len()).unwrap_or(0);
        targets.push((root.to_path_buf(), size, 1));
        return (targets, dirs);
    }
    let mut walker = WalkBuilder::new(root);
    walker
        .max_depth(Some(depth))
        .git_ignore(gitignore)
        .ignore(gitignore)
        .hidden(true);
    util::agentignore::apply(&mut walker, respect_agentignore);

    for result in walker.build() {
        let Ok(entry) = result else { continue };
        if entry.depth() == 0 {
            continue;
        }
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        if is_dir {
            dirs.push(CollectedDir {
                rel_path: rel_display(root, entry.path()),
            });
        } else {
            let size = entry.metadata().ok().map(|m| m.len()).unwrap_or(0);
            targets.push((entry.path().to_path_buf(), size, entry.depth()));
        }
    }
    targets.sort();
    (targets, dirs)
}

/// Per-file shield shared with `trace_symbol`.
pub const MAX_FILE_BYTES_PUBLIC: u64 = MAX_FILE_BYTES;

pub async fn collect(args: &SliceCodebaseArgs) -> Collection {
    let (targets, dirs) = walk(&args.path, args.depth, args.respect_agentignore);
    let mut files: Vec<CollectedFile> = Vec::new();

    let scanned_files = targets.len();
    for (path, size, depth) in targets {
        let rel_path = rel_display(&args.path, &path);
        let ftype = FileType::from_path(&path);
        let language = if ftype == FileType::Unknown {
            None
        } else {
            Some(ftype.to_string())
        };

        if size > MAX_FILE_BYTES {
            files.push(CollectedFile {
                rel_path,
                size,
                depth,
                language,
                content: None,
                json: None,
                skip_reason: Some(SkipReason::FileTooLarge),
            });
            continue;
        }
        if ftype == FileType::Unknown {
            files.push(CollectedFile {
                rel_path,
                size,
                depth,
                language,
                content: None,
                json: None,
                skip_reason: Some(SkipReason::Unsupported),
            });
            continue;
        }
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => {
                files.push(CollectedFile {
                    rel_path,
                    size,
                    depth,
                    language,
                    content: None,
                    json: None,
                    skip_reason: Some(SkipReason::ReadError),
                });
                continue;
            }
        };
        let json = parse_with_spans_opts(&content, ftype, args.enable_usages)
            .await
            .ok();
        let skip_reason = if json.is_none() {
            Some(SkipReason::ParseError)
        } else {
            None
        };
        files.push(CollectedFile {
            rel_path,
            size,
            depth,
            language,
            content: Some(content),
            json,
            skip_reason,
        });
    }

    Collection {
        files,
        dirs,
        scanned_files,
    }
}
