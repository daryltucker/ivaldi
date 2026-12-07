//! # `.ivaldi/` — the project's state directory, and the snapshot gate
//!
//! ## PURPOSE
//! Three small answers every mutation needs: make the state directory
//! private and self-ignoring (`ensure`), decide whether git ignores a path
//! (`is_git_ignored` — the snapshot gate), and reduce content-bearing
//! parameters to length+hash for ignored targets (`redact`).
//!
//! ## WHY A GIT-IGNORE GATE
//! Ignored paths are where secrets, local state and build output live.
//! A pre-write copy of `.env` in `.ivaldi/backups/` is a second copy of a
//! secret on disk; the event (who wrote what, where, checksums) is still
//! worth keeping. Tracked files are already in `.git/objects` on every
//! commit, so copying them adds no new exposure. No repository means no
//! signal, and everything is snapshotted — the uncommitted project is
//! exactly the one that needs undo most.

use serde_json::Value;
use std::fs;
use std::io;
use std::path::Path;

/// The ignore rule written into `.ivaldi/.gitignore`: everything, itself
/// included (`*` matches dotfiles), so the project's own `.gitignore` is
/// never edited and a fresh clone recreates the rule with the directory.
pub const SELF_IGNORE: &str = "*\n";

/// Create `.ivaldi/` and `.ivaldi/backups/`, write the self-ignore, and
/// enforce the modes: directories 0700, the journal 0600. Idempotent, so
/// it runs on every open and heals a directory created by an older build.
/// The directory mode is the real gate — nobody else can traverse into
/// `.ivaldi/`, so a briefly-wrong file mode inside is still unreachable.
pub fn ensure(ivaldi_dir: &Path) -> io::Result<()> {
    let backups = ivaldi_dir.join("backups");
    fs::create_dir_all(&backups)?;
    let ignore = ivaldi_dir.join(".gitignore");
    if fs::read_to_string(&ignore).ok().as_deref() != Some(SELF_IGNORE) {
        fs::write(&ignore, SELF_IGNORE)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(ivaldi_dir, fs::Permissions::from_mode(0o700))?;
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o700))?;
        for file in ["journal.jsonl", ".gitignore"] {
            let p = ivaldi_dir.join(file);
            if p.exists() {
                fs::set_permissions(&p, fs::Permissions::from_mode(0o600))?;
            }
        }
    }
    Ok(())
}

/// Would git ignore `path`? Asks the repository that owns the path
/// (discovered from its parent, so a path that does not exist yet is
/// answered too) with libgit2's own rules — nested `.gitignore` files,
/// `.git/info/exclude`, the global excludes file. Not ivaldi root
/// discovery: it never decides where `./` is. No repository, a bare
/// repository, or any error → `false` (not ignored → snapshot).
pub fn is_git_ignored(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    let Ok(repo) = git2::Repository::discover(parent) else {
        return false;
    };
    let Some(workdir) = repo.workdir() else {
        return false;
    };
    let rel = match path.strip_prefix(workdir) {
        Ok(rel) => rel.to_path_buf(),
        Err(_) => {
            // Symlinked or non-canonical parents: compare canonical forms.
            let (Ok(w), Ok(p)) = (fs::canonicalize(workdir), fs::canonicalize(parent)) else {
                return false;
            };
            match p.strip_prefix(&w) {
                Ok(rel_parent) => rel_parent.join(path.file_name().unwrap_or_default()),
                Err(_) => return false,
            }
        }
    };
    repo.is_path_ignored(rel).unwrap_or(false)
}

/// Replace every string leaf with `{"bytes": n, "sha256": hex}`; numbers,
/// booleans and nulls are kept. Every string is treated as content on
/// purpose: `content`, `replacement`, `anchor`, `grep`, a section name
/// — all of them carry file text.
pub fn redact(params: &Value) -> Value {
    match params {
        Value::String(s) => {
            use sha2::{Digest, Sha256};
            let mut hasher = Sha256::new();
            hasher.update(s.as_bytes());
            serde_json::json!({ "bytes": s.len(), "sha256": format!("{:x}", hasher.finalize()) })
        }
        Value::Array(items) => Value::Array(items.iter().map(redact).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), redact(v))).collect())
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn repo_with_ignore(rule: &str) -> TempDir {
        let dir = TempDir::new().unwrap();
        git2::Repository::init(dir.path()).unwrap();
        fs::write(dir.path().join(".gitignore"), rule).unwrap();
        dir
    }

    #[test]
    fn ignored_by_root_rule_nested_rule_and_info_exclude() {
        let dir = repo_with_ignore(".env\n");
        let root = dir.path();
        assert!(is_git_ignored(&root.join(".env")));
        assert!(!is_git_ignored(&root.join("app.rs")));
        assert!(
            is_git_ignored(&root.join(".env")),
            "a path that does not exist yet"
        );

        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub/.gitignore"), "local.toml\n").unwrap();
        assert!(is_git_ignored(&root.join("sub/local.toml")));
        assert!(!is_git_ignored(&root.join("local.toml")));

        fs::write(root.join(".git/info/exclude"), "scratch/\n").unwrap();
        fs::create_dir_all(root.join("scratch")).unwrap();
        assert!(is_git_ignored(&root.join("scratch/x.txt")));
    }

    #[test]
    fn no_repository_means_not_ignored() {
        let dir = TempDir::new().unwrap();
        assert!(!is_git_ignored(&dir.path().join(".env")));
    }

    #[test]
    fn the_state_dir_is_ignored_after_ensure() {
        let dir = repo_with_ignore("");
        let ivaldi = dir.path().join(".ivaldi");
        ensure(&ivaldi).unwrap();
        assert_eq!(
            fs::read_to_string(ivaldi.join(".gitignore")).unwrap(),
            "*\n"
        );
        assert!(is_git_ignored(&ivaldi.join("journal.jsonl")));
        assert!(is_git_ignored(&ivaldi.join("backups/abc_x.txt")));
        // Idempotent: a second call changes nothing.
        ensure(&ivaldi).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&ivaldi).unwrap().permissions().mode() & 0o777,
                0o700
            );
            assert_eq!(
                fs::metadata(ivaldi.join("backups"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
    }

    #[test]
    fn redact_hashes_every_string_and_keeps_scalars() {
        let out = redact(&serde_json::json!({
            "replacement": "abc", "from_line": 3, "preview": false,
            "edits": [{"anchor": "x"}], "section": null
        }));
        assert_eq!(out["replacement"]["bytes"], 3);
        assert_eq!(
            out["replacement"]["sha256"],
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(out["from_line"], 3);
        assert_eq!(out["preview"], false);
        assert_eq!(out["edits"][0]["anchor"]["bytes"], 1);
        assert!(out["section"].is_null());
        assert!(!out.to_string().contains("abc"));
    }
}
