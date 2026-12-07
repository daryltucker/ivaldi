//! Git Read Operations
//!
//! Read-only git history access via git2 crate.
//! Supports blame, log, diff, and search operations.

pub mod raw;
pub mod sync;
pub mod types;

pub use types::{GitAction, GitReadArgs};

use crate::IvaldiResponse;
use git2::Repository;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Perform git read operation
pub async fn git_read(
    args: GitReadArgs,
    session_project_root: Option<&PathBuf>,
) -> IvaldiResponse<Value> {
    use crate::error::IvaldiError;

    // Determine repository root
    let repo_root = match args.project_root.as_ref().or(session_project_root) {
        Some(root) => root.clone(),
        None => {
            return IvaldiResponse::from_error(IvaldiError::InvalidArgument(
                "No project_root available. Cannot locate git repository.".into(),
            ));
        }
    };

    // The per-action requirements are checked before any git work: a
    // `diff` without `from` is refused naming the action and the field.
    let action = match args.into_action() {
        Ok(action) => action,
        Err(e) => return IvaldiResponse::from_error(e),
    };

    // We use spawn_blocking because git2::Repository is not Sync and its operations are CPU-bound C calls.
    let res = tokio::task::spawn_blocking(move || {
        // Discover repo inside the thread
        let repo = match Repository::discover(&repo_root) {
            Ok(r) => r,
            Err(e) => return IvaldiResponse::from_error(IvaldiError::Git(e)),
        };

        // Tool paths arrive absolute (the server resolves every path against
        // `./`), but git2 pathspecs and blame need repo-relative paths: an
        // absolute pathspec silently matched nothing, so `log` + `path`
        // returned `[]` and `blame` failed with "should be relative".
        let rel = |p: Option<PathBuf>| p.map(|p| repo_relative(&repo, &p));
        match action {
            GitAction::Blame { path, lines } => {
                let path = repo_relative(&repo, &path);
                sync::git_blame_sync(&repo, &path, lines.as_deref())
            }
            GitAction::Log { path, limit, since } => {
                sync::git_log_sync(&repo, rel(path).as_deref(), limit, since.as_deref())
            }
            GitAction::Diff {
                from,
                to,
                path,
                stat_only,
            } => sync::git_diff_sync(&repo, &from, &to, rel(path).as_deref(), Some(stat_only)),
            GitAction::Search { query, path, limit } => {
                sync::git_search_sync(&repo, &query, rel(path).as_deref(), limit)
            }
            GitAction::Raw { args } => {
                // The work tree, not the server's cwd (which `raw` used before).
                let root = repo.workdir().unwrap_or_else(|| repo.path()).to_path_buf();
                raw::git_raw_sync(args, &root)
            }
        }
    })
    .await;

    match res {
        Ok(response) => response,
        Err(e) => IvaldiResponse::from_error(IvaldiError::Internal(format!(
            "Git operation panicked: {}",
            e
        ))),
    }
}

/// An absolute path inside the work tree, made relative to it. Relative paths
/// and paths outside the work tree pass through for git to judge.
fn repo_relative(repo: &Repository, path: &Path) -> PathBuf {
    let Some(workdir) = repo.workdir() else {
        return path.to_path_buf();
    };
    if !path.is_absolute() {
        return path.to_path_buf();
    }
    let workdir = std::fs::canonicalize(workdir).unwrap_or_else(|_| workdir.to_path_buf());
    let path_c = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path_c
        .strip_prefix(&workdir)
        .or_else(|_| path.strip_prefix(&workdir))
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A one-commit repo touching `src/a.txt`, built with git2 (no git CLI).
    fn repo_with_commit() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::init(dir.path()).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/a.txt"), "one\n").unwrap();
        let mut index = repo.index().unwrap();
        index.add_path(Path::new("src/a.txt")).unwrap();
        index.write().unwrap();
        let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
        let sig = git2::Signature::now("t", "t@example.invalid").unwrap();
        repo.commit(Some("HEAD"), &sig, &sig, "add a", &tree, &[])
            .unwrap();
        let root = dir.path().to_path_buf();
        (dir, root)
    }

    #[tokio::test]
    async fn log_with_absolute_path_finds_the_commit() {
        let (_dir, root) = repo_with_commit();
        let args: GitReadArgs = serde_json::from_value(serde_json::json!({
            "action": "log",
            "path": root.join("src/a.txt"),
        }))
        .unwrap();
        let resp = git_read(args, Some(&root)).await;
        let commits = resp.content.unwrap()["commits"].as_array().unwrap().len();
        assert_eq!(commits, 1, "absolute path must not silently match nothing");
    }

    fn advisory_texts(resp: &IvaldiResponse<Value>) -> Vec<String> {
        resp.advisory
            .iter()
            .map(|a| a.content.as_str().unwrap_or_default().to_string())
            .collect()
    }

    /// `log` with a pathspec that matches nothing must not be a bare
    /// `{"commits":[]}` — a typo'd path would be indistinguishable from "the
    /// history is empty". The empty result with a filter names the pathspec.
    #[tokio::test]
    async fn log_empty_with_pathspec_carries_an_advisory() {
        let (_dir, root) = repo_with_commit();
        let args: GitReadArgs = serde_json::from_value(serde_json::json!({
            "action": "log",
            "path": root.join("src/does-not-exist.txt"),
        }))
        .unwrap();
        let resp = git_read(args, Some(&root)).await;
        assert!(!resp.is_error, "{:?}", resp.error);
        let advisories = advisory_texts(&resp);
        let commits = resp.content.unwrap()["commits"].as_array().unwrap().len();
        assert_eq!(commits, 0);
        assert!(
            advisories
                .iter()
                .any(|t| t.contains("does-not-exist.txt") && t.contains("no commits")),
            "an empty log with a pathspec must name it: {advisories:?}"
        );
    }

    /// The advisory is for empty-with-filter only — a found commit must
    /// not carry it (advisory noise is its own defect class).
    #[tokio::test]
    async fn log_nonempty_carries_no_empty_advisory() {
        let (_dir, root) = repo_with_commit();
        let args: GitReadArgs = serde_json::from_value(serde_json::json!({
            "action": "log",
            "path": root.join("src/a.txt"),
        }))
        .unwrap();
        let resp = git_read(args, Some(&root)).await;
        let advisories = advisory_texts(&resp);
        assert!(
            !advisories.iter().any(|t| t.contains("no commits")),
            "a non-empty log must not carry the empty advisory: {advisories:?}"
        );
    }

    fn raw(root: &Path, args: &[&str]) -> GitReadArgs {
        serde_json::from_value(serde_json::json!({
            "action": "raw",
            "args": args,
            "project_root": root,
        }))
        .unwrap()
    }

    fn head_name(root: &Path) -> String {
        Repository::open(root)
            .unwrap()
            .head()
            .unwrap()
            .shorthand()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn raw_refuses_global_options_that_retarget_or_reconfigure_git() {
        // `-C <repo> checkout` used to run: a "read-only" tool switched branches.
        let (_dir, root) = repo_with_commit();
        let repo = Repository::open(&root).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("other", &head, false).unwrap();
        let before = head_name(&root);

        let root_s = root.to_string_lossy().to_string();
        let resp = git_read(
            raw(&root, &["-C", &root_s, "checkout", "other"]),
            Some(&root),
        )
        .await;
        assert!(resp.is_error, "a leading global option must be refused");
        assert_eq!(head_name(&root), before, "HEAD moved: raw ran a checkout");
    }

    #[tokio::test]
    async fn raw_refuses_options_that_write_files() {
        let (dir, root) = repo_with_commit();
        let out = dir.path().join("written-by-git.txt");
        let flag = format!("--output={}", out.display());
        let resp = git_read(raw(&root, &["log", "-1", &flag]), Some(&root)).await;
        assert!(resp.is_error, "--output writes a file and must be refused");
        assert!(!out.exists(), "git wrote {}", out.display());
    }

    #[tokio::test]
    async fn raw_refuses_mutating_subcommands_before_running_anything() {
        let (_dir, root) = repo_with_commit();
        let repo = Repository::open(&root).unwrap();
        let head = repo.head().unwrap().peel_to_commit().unwrap();
        repo.branch("other", &head, false).unwrap();
        let before = head_name(&root);
        for args in [
            vec!["checkout", "other"],
            vec!["switch", "other"],
            vec!["reset", "--hard", "HEAD"],
            vec!["branch", "new-one"],
            vec!["tag", "v9"],
            vec!["push", "origin", "HEAD"],
            vec!["clean", "-fdx"],
            vec!["config", "user.name", "x"],
            vec!["stash"],
        ] {
            let resp = git_read(raw(&root, &args), Some(&root)).await;
            assert!(resp.is_error, "{args:?} must be refused");
            assert_eq!(resp.error.as_ref().unwrap().code, "invalid_arg", "{args:?}");
        }
        assert_eq!(head_name(&root), before);
        let repo = Repository::open(&root).unwrap();
        assert!(
            repo.find_branch("new-one", git2::BranchType::Local)
                .is_err()
        );
        assert!(repo.find_reference("refs/tags/v9").is_err());
    }

    #[tokio::test]
    async fn raw_refuses_abbreviated_and_bundled_dangerous_options() {
        let (dir, root) = repo_with_commit();
        let out = dir.path().join("abbrev.txt");
        let abbrev = format!("--out={}", out.display());
        for args in [
            vec!["log", "-1", abbrev.as_str()],
            vec!["grep", "-iOvim", "one"],
            vec!["diff", "--ext-diff"],
            vec!["show", "--textconv", "HEAD"],
            vec!["cat-file", "--filters", "HEAD:src/a.txt"],
        ] {
            let resp = git_read(raw(&root, &args), Some(&root)).await;
            assert!(resp.is_error, "{args:?} must be refused");
        }
        assert!(!out.exists());
    }

    #[tokio::test]
    async fn raw_read_runs_in_the_project_repo_not_the_process_cwd() {
        // The test process's cwd is some other directory (the crate); the
        // log must come from the temp repo passed as project_root.
        let (_dir, root) = repo_with_commit();
        let resp = git_read(raw(&root, &["log", "--format=%s", "-1"]), Some(&root)).await;
        assert!(!resp.is_error, "{:?}", resp.error);
        let content = resp.content.unwrap();
        assert_eq!(content["exit_code"], 0, "{content}");
        assert_eq!(
            content["stdout"].as_str().unwrap().trim(),
            "add a",
            "{content}"
        );
    }

    #[tokio::test]
    async fn blame_with_absolute_path_succeeds() {
        let (_dir, root) = repo_with_commit();
        let args: GitReadArgs = serde_json::from_value(serde_json::json!({
            "action": "blame",
            "path": root.join("src/a.txt"),
        }))
        .unwrap();
        let resp = git_read(args, Some(&root)).await;
        assert!(
            !resp.is_error,
            "blame on an absolute path: {:?}",
            resp.error
        );
    }
}
