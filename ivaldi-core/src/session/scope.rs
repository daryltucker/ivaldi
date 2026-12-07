//! # Path scope — `./` and the ceiling
//!
//! ## PURPOSE
//! The one place a tool path becomes a filesystem path. Every path field a
//! tool accepts — `path`, `paths[]`, `edits[].path`, `run_command.cwd`, git
//! paths — goes through [`PathScope::resolve`], so there is exactly one answer
//! to "where am I" and one answer to "may I touch this".
//!
//! ## THE MODEL
//! - `./` is where the client opened us (the process cwd), unless
//!   `session_init` or `initializationOptions.project_root` says otherwise.
//!   A relative path joins `./` and nothing else. There is no fallthrough —
//!   the old project → session → `IVALDI_ROOT` → `$HOME` chain silently read
//!   `~/.bash_aliases` for a relative `.bash_aliases` and the parent repo's
//!   README for a session's own `README.md`.
//! - The ceiling is `IVALDI_ROOT` if set (a `:`-separated list is honoured;
//!   before this, a list named one nonexistent directory and the tier never
//!   matched), else the project root. Every path, read or write, must
//!   canonicalise inside it — `..` and symlinks cannot step out.
//! - The ceiling is soft: it binds ivaldi's own file tools. `run_command`
//!   runs a real program and a shell can `cd /`; hard containment there is
//!   the opt-in bubblewrap isolation mode.

use crate::error::IvaldiError;
use crate::util::path::expand_tilde;
use std::env;
use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};

use super::types::Session;

/// `./` plus the ceiling, resolved once per call.
#[derive(Debug, Clone)]
pub struct PathScope {
    /// `./` exactly as the session spells it (kept for display).
    cwd: PathBuf,
    /// `./` canonicalised (used for containment).
    cwd_canonical: PathBuf,
    /// Canonicalised ceiling roots; a path inside any one is allowed.
    ceilings: Vec<PathBuf>,
    /// The ceiling came from `IVALDI_ROOT` (changes the refusal wording).
    from_env: bool,
}

impl PathScope {
    /// Build a scope. `ivaldi_root` is the raw `IVALDI_ROOT` value; `None` or
    /// empty means unset, and the ceiling falls back to `project_root`.
    pub fn new(cwd: &Path, project_root: &Path, ivaldi_root: Option<&OsStr>) -> Self {
        let listed: Vec<PathBuf> = ivaldi_root
            .filter(|v| !v.is_empty())
            .map(|v| {
                env::split_paths(v)
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| canonical_or_lexical(&expand_tilde(p)))
                    .collect()
            })
            .unwrap_or_default();
        let from_env = !listed.is_empty();
        let ceilings = if from_env {
            listed
        } else {
            vec![canonical_or_lexical(project_root)]
        };
        Self {
            cwd: cwd.to_path_buf(),
            cwd_canonical: canonical_or_lexical(cwd),
            ceilings,
            from_env,
        }
    }

    /// The scope for a session, reading `IVALDI_ROOT` from the environment.
    pub fn for_session(session: &Session) -> Self {
        Self::new(
            &session.cwd,
            &session.project_root,
            env::var_os("IVALDI_ROOT").as_deref(),
        )
    }

    /// `./` as the session spells it.
    pub fn cwd(&self) -> &Path {
        &self.cwd
    }

    /// Resolve a tool path: expand `~`, join to `./` if relative,
    /// canonicalise, and refuse anything outside the ceiling.
    ///
    /// The path need not exist (a file about to be written): its deepest
    /// existing ancestor is canonicalised and the remainder is normalised
    /// lexically, which is sound because nonexistent components cannot be
    /// symlinks. A dangling symlink is refused — its target cannot be proven
    /// to stay inside.
    pub fn resolve(&self, path: &Path) -> Result<PathBuf, IvaldiError> {
        if !self.inside(&self.cwd_canonical) {
            return Err(IvaldiError::OutsideRoot(format!(
                "./ is {}, which is outside {}. Ivaldi tools refuse every path until \
                 the client is opened inside it or the ceiling is changed.",
                self.cwd.display(),
                self.ceiling_label()
            )));
        }

        let expanded = expand_tilde(path);
        let joined = if expanded.is_absolute() {
            expanded
        } else {
            self.cwd.join(expanded)
        };
        let canonical = canonicalise_lenient(&joined)?;

        if !self.inside(&canonical) {
            return Err(IvaldiError::OutsideRoot(format!(
                "{} resolves to {}, outside {}. Ivaldi tools do not touch paths \
                 outside it{}",
                path.display(),
                canonical.display(),
                self.ceiling_label(),
                if self.from_env {
                    "."
                } else {
                    " (set IVALDI_ROOT to widen it)."
                }
            )));
        }

        // Keep the session's spelling for paths under ./ (a symlinked cwd
        // would otherwise surface its target in every response).
        Ok(match canonical.strip_prefix(&self.cwd_canonical) {
            Ok(rest) if rest.as_os_str().is_empty() => self.cwd.clone(),
            Ok(rest) => self.cwd.join(rest),
            Err(_) => canonical,
        })
    }

    fn inside(&self, canonical: &Path) -> bool {
        self.ceilings.iter().any(|c| canonical.starts_with(c))
    }

    fn ceiling_label(&self) -> String {
        let roots = self
            .ceilings
            .iter()
            .map(|c| c.display().to_string())
            .collect::<Vec<_>>()
            .join(":");
        if self.from_env {
            format!("IVALDI_ROOT ({roots})")
        } else {
            format!("the project root ({roots})")
        }
    }
}

/// Canonicalise if the path exists; otherwise normalise it lexically.
/// Used for the ceiling and `./`, which are configuration, not targets.
fn canonical_or_lexical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| normalise_lexically(p))
}

/// Canonicalise the deepest existing ancestor of an absolute path and append
/// the (lexically normalised) remainder.
fn canonicalise_lenient(path: &Path) -> Result<PathBuf, IvaldiError> {
    let mut existing = path;
    let mut remainder: Vec<&OsStr> = Vec::new();
    // symlink_metadata, not exists(): a dangling link "doesn't exist" to
    // exists(), and treating it as a plain missing component would let a
    // write follow it out of the ceiling.
    while existing.symlink_metadata().is_err() {
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                remainder.push(name);
                existing = parent;
            }
            // `..` or the filesystem root as the last component: nothing
            // exists to anchor on; normalise what we have.
            _ => return Ok(normalise_lexically(path)),
        }
    }
    let mut base = std::fs::canonicalize(existing).map_err(|_| {
        IvaldiError::OutsideRoot(format!(
            "{} is a dangling symlink; its target cannot be proven to stay inside the root",
            existing.display()
        ))
    })?;
    for name in remainder.into_iter().rev() {
        if name == ".." {
            base.pop();
        } else if name != "." {
            base.push(name);
        }
    }
    Ok(base)
}

/// Resolve `.` and `..` without touching the filesystem.
fn normalise_lexically(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn scope(cwd: &Path, project: &Path, ivaldi_root: Option<&str>) -> PathScope {
        PathScope::new(cwd, project, ivaldi_root.map(OsStr::new))
    }

    #[test]
    fn relative_joins_dot_only() {
        let t = tempdir().unwrap();
        let project = t.path().join("p");
        let sub = project.join("sub");
        fs::create_dir_all(&sub).unwrap();
        // The same name exists at the project root; ./ (sub) must still win
        // even though only the project-root copy exists.
        fs::write(project.join("README.md"), "root").unwrap();
        let s = scope(&sub, &project, None);
        assert_eq!(
            s.resolve(Path::new("README.md")).unwrap(),
            sub.join("README.md")
        );
    }

    #[test]
    fn missing_file_inside_is_allowed_for_creation() {
        let t = tempdir().unwrap();
        let s = scope(t.path(), t.path(), None);
        assert_eq!(
            s.resolve(Path::new("new/dir/file.txt")).unwrap(),
            t.path().join("new/dir/file.txt")
        );
    }

    #[test]
    fn dotdot_out_of_the_ceiling_is_refused() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        fs::create_dir_all(&p).unwrap();
        let s = scope(&p, &p, None);
        let err = s.resolve(Path::new("../x.txt")).unwrap_err();
        assert_eq!(err.code(), "outside_root");
        // Through a nonexistent directory, too.
        let err = s.resolve(Path::new("ghost/../../x.txt")).unwrap_err();
        assert_eq!(err.code(), "outside_root");
    }

    #[test]
    fn dotdot_that_stays_inside_is_fine() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        fs::create_dir_all(p.join("a")).unwrap();
        let s = scope(&p.join("a"), &p, None);
        assert_eq!(s.resolve(Path::new("../b.txt")).unwrap(), p.join("b.txt"));
    }

    #[test]
    fn symlink_out_of_the_ceiling_is_refused() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        let out = t.path().join("out");
        fs::create_dir_all(&p).unwrap();
        fs::create_dir_all(&out).unwrap();
        std::os::unix::fs::symlink(&out, p.join("link")).unwrap();
        let s = scope(&p, &p, None);
        assert_eq!(
            s.resolve(Path::new("link/new.txt")).unwrap_err().code(),
            "outside_root"
        );
    }

    #[test]
    fn dangling_symlink_is_refused() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        fs::create_dir_all(&p).unwrap();
        std::os::unix::fs::symlink(t.path().join("nowhere"), p.join("dangle")).unwrap();
        let s = scope(&p, &p, None);
        assert_eq!(
            s.resolve(Path::new("dangle")).unwrap_err().code(),
            "outside_root"
        );
    }

    #[test]
    fn absolute_outside_is_refused_and_inside_passes() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        fs::create_dir_all(&p).unwrap();
        let s = scope(&p, &p, None);
        assert_eq!(
            s.resolve(&t.path().join("x")).unwrap_err().code(),
            "outside_root"
        );
        assert_eq!(s.resolve(&p.join("y")).unwrap(), p.join("y"));
    }

    #[test]
    fn tilde_is_not_a_backdoor() {
        let t = tempdir().unwrap();
        let s = scope(t.path(), t.path(), None);
        // ~ expands to $HOME, which is not inside a temp project.
        assert_eq!(
            s.resolve(Path::new("~/.bashrc")).unwrap_err().code(),
            "outside_root"
        );
    }

    #[test]
    fn ivaldi_root_list_admits_each_tree() {
        let t = tempdir().unwrap();
        let a = t.path().join("a");
        let b = t.path().join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let list = format!("{}:{}", a.display(), b.display());
        let s = scope(&a, &a, Some(&list));
        assert_eq!(s.resolve(&b.join("f")).unwrap(), b.join("f"));
        assert_eq!(
            s.resolve(&t.path().join("c")).unwrap_err().code(),
            "outside_root"
        );
    }

    #[test]
    fn ivaldi_root_widens_beyond_the_project() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        fs::create_dir_all(&p).unwrap();
        let root = t.path().to_string_lossy().to_string();
        let s = scope(&p, &p, Some(&root));
        assert_eq!(
            s.resolve(Path::new("../sibling.txt")).unwrap(),
            t.path().canonicalize().unwrap().join("sibling.txt")
        );
    }

    #[test]
    fn dot_outside_a_set_ivaldi_root_refuses_everything() {
        let t = tempdir().unwrap();
        let p = t.path().join("p");
        let fence = t.path().join("fence");
        fs::create_dir_all(&p).unwrap();
        fs::create_dir_all(&fence).unwrap();
        let s = scope(&p, &p, Some(&fence.to_string_lossy()));
        let err = s.resolve(Path::new("a.txt")).unwrap_err();
        assert_eq!(err.code(), "outside_root");
        assert!(err.to_string().contains("IVALDI_ROOT"), "{err}");
    }

    #[test]
    fn empty_ivaldi_root_means_unset() {
        let t = tempdir().unwrap();
        let s = scope(t.path(), t.path(), Some(""));
        assert!(s.resolve(Path::new("f")).is_ok());
        assert!(!s.from_env);
    }

    #[test]
    fn symlinked_cwd_keeps_its_spelling() {
        let t = tempdir().unwrap();
        let real = t.path().join("real");
        fs::create_dir_all(&real).unwrap();
        let alias = t.path().join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        let s = scope(&alias, &alias, None);
        assert_eq!(s.resolve(Path::new("f.txt")).unwrap(), alias.join("f.txt"));
    }
}
