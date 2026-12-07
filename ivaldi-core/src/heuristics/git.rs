use super::Heuristic;
use crate::advisory::AdvisoryMessage;
use crate::undo::state_dir;
use std::path::Path;

/// Reports whether git ignores the target path — the same answer the
/// snapshot gate uses (`undo::state_dir::is_git_ignored`), so an agent
/// reading the advisory knows the write will be journaled without a copy.
/// The earlier version only sniffed a `.tmp` suffix; the "gitignored
/// status" the advisory catalogue promised was never checked.
pub struct GitAwareness;

impl Heuristic for GitAwareness {
    fn id(&self) -> &'static str {
        "git_awareness"
    }
    fn description(&self) -> &'static str {
        "Reports a target that git ignores (no snapshot will be kept for it)"
    }

    fn check_pre(&self, path: &Path, _op: &str) -> Option<AdvisoryMessage> {
        if state_dir::is_git_ignored(path) {
            return Some(AdvisoryMessage::tool_info(serde_json::json!({
                "git_status": "ignored",
                "path": path.display().to_string(),
                "note": "git ignores this path: the write is journaled but not snapshotted, so undo will not restore it.",
            })));
        }
        None
    }
}

impl GitAwareness {
    pub fn apply(path: &Path) -> Option<AdvisoryMessage> {
        Self.check_pre(path, "unknown")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ignored_path_yields_the_advisory() {
        let dir = tempfile::tempdir().expect("tempdir");
        git2::Repository::init(dir.path()).unwrap();
        std::fs::write(dir.path().join(".gitignore"), "*.tmp\n").unwrap();
        let path = dir.path().join("scratch.tmp");
        let advisory = GitAwareness::apply(&path).expect("advisory for an ignored path");
        assert!(advisory.content.to_string().contains("ignored"));
        let heuristic = GitAwareness;
        assert_eq!(heuristic.id(), "git_awareness");
        assert!(!heuristic.description().is_empty());
    }

    #[test]
    fn a_tracked_path_and_a_path_outside_any_repo_are_silent() {
        let dir = tempfile::tempdir().expect("tempdir");
        git2::Repository::init(dir.path()).unwrap();
        assert!(GitAwareness::apply(&dir.path().join("normal.rs")).is_none());
        let no_repo = tempfile::tempdir().expect("tempdir");
        assert!(GitAwareness::apply(&no_repo.path().join("scratch.tmp")).is_none());
    }
}
