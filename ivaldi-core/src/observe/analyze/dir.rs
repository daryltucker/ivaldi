//! analyze_dir: one capped walk (gitignore off, hidden skipped,
//! .agentignore honoured) building the annotated tree.

use super::summary::compute_ast_summary;
use super::{AnalyzeDirArgs, AstSummary, DirAnalysis, FileNode};
use crate::{IvaldiResponse, util};
use ignore::WalkBuilder;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

pub(super) fn analyze_dir(args: AnalyzeDirArgs) -> IvaldiResponse<DirAnalysis> {
    let root = args.path.clone();
    let mut walker = WalkBuilder::new(&root);
    walker
        .max_depth(Some(args.max_depth))
        .git_ignore(false)
        .ignore(false)
        .hidden(true);
    util::agentignore::apply(&mut walker, args.respect_agentignore);
    #[derive(Default)]
    struct EntryMeta {
        is_dir: bool,
        size: u64,
    }
    let mut entries: HashMap<PathBuf, EntryMeta> = HashMap::new();
    let mut file_count: usize = 0;
    let mut dir_count: usize = 0;
    let mut total_size: u64 = 0;
    let mut extensions: BTreeMap<String, usize> = BTreeMap::new();
    for result in walker.build() {
        let Ok(entry) = result else { continue };
        if entry.depth() == 0 {
            continue;
        }
        let path = entry.path().to_path_buf();
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false);
        let size = entry.metadata().ok().map(|m| m.len()).unwrap_or(0);
        entries.insert(path.clone(), EntryMeta { is_dir, size });
        if is_dir {
            dir_count += 1;
        } else {
            file_count += 1;
            total_size += size;
            let ext = entry
                .path()
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_else(|| "no_ext".to_string());
            *extensions.entry(ext).or_default() += 1;
        }
    }
    let mut ast_map: HashMap<PathBuf, Option<AstSummary>> = HashMap::new();
    if args.with_ast {
        for (path, meta) in entries.iter() {
            if meta.is_dir {
                continue;
            }
            if meta.size > 10 * 1024 * 1024 {
                ast_map.insert(path.clone(), None);
                continue;
            }
            ast_map.insert(path.clone(), compute_ast_summary(path, args.enable_usages));
        }
    }
    let mut children_by_parent: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for path in entries.keys() {
        if let Some(parent) = path.parent() {
            children_by_parent
                .entry(parent.to_path_buf())
                .or_default()
                .push(path.clone());
        }
    }
    for children in children_by_parent.values_mut() {
        children.sort_by(|a, b| {
            let a_is_dir = entries.get(a).map(|e| e.is_dir).unwrap_or(false);
            let b_is_dir = entries.get(b).map(|e| e.is_dir).unwrap_or(false);
            match (a_is_dir, b_is_dir) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                _ => a.file_name().cmp(&b.file_name()),
            }
        });
    }
    fn build_tree(
        path: &Path,
        entries: &HashMap<PathBuf, EntryMeta>,
        children_by_parent: &HashMap<PathBuf, Vec<PathBuf>>,
        ast_map: &HashMap<PathBuf, Option<AstSummary>>,
    ) -> FileNode {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let meta = entries.get(path);
        let is_dir = meta.map(|m| m.is_dir).unwrap_or_else(|| path.is_dir());
        let size = meta.map(|m| m.size);
        let children = if is_dir {
            let kids = children_by_parent
                .get(path)
                .map(|cps| {
                    cps.iter()
                        .map(|cp| build_tree(cp, entries, children_by_parent, ast_map))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some(kids)
        } else {
            None
        };
        let ast = if is_dir {
            None
        } else {
            ast_map.get(path).and_then(|v| v.clone())
        };
        FileNode {
            name,
            is_dir,
            children,
            size,
            ast,
        }
    }
    let root_meta = EntryMeta {
        is_dir: true,
        size: 0,
    };
    entries.insert(root.clone(), root_meta);
    // The root is deliberately NOT added to
    // `dir_count` here. The walker above skips `depth() == 0` (the root
    // itself) and increments `dir_count` for every subdirectory it
    // visits, so `dir_count` is exactly the number of subdirectories
    // BELOW the analyzed root — 0 for an empty directory. The `entries.insert` above stays: it only
    // feeds `build_tree` the root's metadata, not the count.
    let root_node = build_tree(&root, &entries, &children_by_parent, &ast_map);
    IvaldiResponse::success(DirAnalysis {
        path: root,
        file_count,
        dir_count,
        total_size_bytes: total_size,
        extensions,
        structure: root_node,
    })
}
