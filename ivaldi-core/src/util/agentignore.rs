//! # .agentignore Helper
//!
//! Centralized logic for applying `.agentignore` to an `ignore::WalkBuilder`.
//! Keeps the per-tool logic consistent: per-directory `.agentignore` files
//! through the `ignore` crate, plus a global `~/.agentignore` as a baseline.
//!
//! ## Philosophy
//! `.agentignore` is a signal-to-noise filter for agent file-walking, NOT a
//! security boundary. Explicit-path tools (read_file, edit_file) never respect it.
//! Agents can bypass it with `respect_agentignore: false` per tool call.
//!
//! ## Resolution order (last wins / most specific wins):
//! 1. `~/.agentignore` — user-global defaults (lowest priority)
//! 2. `./.agentignore` — per-directory project overrides (higher priority)

use crate::AdvisoryMessage;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// Names a walk can meet that are noise to an agent and the reason an
/// `.agentignore` exists: build output, dependencies, lockfiles.
const NOISE_DIRS: [&str; 7] = [
    "target",
    "node_modules",
    "__pycache__",
    "dist",
    "build",
    "vendor",
    "venv",
];
const NOISE_FILES: [&str; 7] = [
    "Cargo.lock",
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "poetry.lock",
    "uv.lock",
    "Gemfile.lock",
];

/// Advisories every walking tool adds after its walk: two, each only on
/// evidence:
///
/// - **Missing** (once per project per server run): no
///   `.agentignore` applies — none at the root or above it, no
///   `~/.agentignore` — and the walk actually went through noise; it names
///   what it saw, so the agent can offer to create one.
/// - **Zero matches** under an active `.agentignore`: the files it excludes
///   were not searched, and `respect_agentignore: false` includes them.
pub fn walk_advisories(
    root: &Path,
    respect: bool,
    walked: &[PathBuf],
    matched: usize,
) -> Vec<AdvisoryMessage> {
    static SEEN: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    let global = home_dir().map(|h| h.join(".agentignore"));
    walk_advisories_with(
        root,
        respect,
        walked,
        matched,
        global.as_deref(),
        SEEN.get_or_init(|| Mutex::new(HashSet::new())),
    )
}

fn walk_advisories_with(
    root: &Path,
    respect: bool,
    walked: &[PathBuf],
    matched: usize,
    global: Option<&Path>,
    seen: &Mutex<HashSet<PathBuf>>,
) -> Vec<AdvisoryMessage> {
    let mut out = Vec::new();
    if !respect {
        return out;
    }
    let dir = if root.is_file() {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    let applies = global.is_some_and(Path::is_file)
        || dir.ancestors().any(|d| d.join(".agentignore").is_file());

    if applies {
        if matched == 0 {
            out.push(AdvisoryMessage::tool_info(
                "0 matches with .agentignore applied: files it excludes were not searched. \
                 respect_agentignore: false searches them too.",
            ));
        }
        return out;
    }

    let noise = noise_seen(dir, walked);
    if noise.is_empty() {
        return out;
    }
    let project = dir
        .ancestors()
        .find(|d| d.join(".git").exists())
        .unwrap_or(dir)
        .to_path_buf();
    let first_time = seen
        .lock()
        .map(|mut s| s.insert(project.clone()))
        .unwrap_or(false);
    if first_time {
        out.push(AdvisoryMessage::tool_info(serde_json::json!({
            "agentignore_missing": project.display().to_string(),
            "seen": noise,
            "note": "No .agentignore applies to this project (none at or above it, no ~/.agentignore), so this walk went through build output, dependencies or lockfiles. A .agentignore at the project root (gitignore syntax) keeps agent walks to source; respect_agentignore: false remains the per-call bypass. Reported once per project per server run."
        })));
    }
    out
}

/// Up to five distinct noise names the walk met, relative to `dir`
/// (`target/`, `Cargo.lock`).
fn noise_seen(dir: &Path, walked: &[PathBuf]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for path in walked {
        let rel = path.strip_prefix(dir).unwrap_or(path);
        let mut label = None;
        let comps: Vec<_> = rel.components().collect();
        for (i, c) in comps.iter().enumerate() {
            let name = c.as_os_str().to_string_lossy();
            let last = i + 1 == comps.len();
            if !last && NOISE_DIRS.contains(&name.as_ref()) {
                let prefix: PathBuf = comps[..=i].iter().collect();
                label = Some(format!("{}/", prefix.display()));
                break;
            }
            if last && NOISE_FILES.contains(&name.as_ref()) {
                label = Some(rel.display().to_string());
            }
        }
        if let Some(l) = label
            && !seen.contains(&l)
        {
            seen.push(l);
            if seen.len() == 5 {
                break;
            }
        }
    }
    seen
}

/// Apply `.agentignore` filtering to a `WalkBuilder`, if `respect` is true.
///
/// Adds:
/// - Global `~/.agentignore` (user home) as a pre-loaded ignore file;
///   patterns are relative to the walk root.
/// - Per-directory `.agentignore` files (via `add_custom_ignore_filename`),
///   searched at every level during the walk.
pub fn apply(builder: &mut ignore::WalkBuilder, respect: bool) {
    if !respect {
        return;
    }

    // 1. Global fallback: ~/.agentignore (loaded once at walk root)
    if let Some(home) = home_dir() {
        let global_path = home.join(".agentignore");
        if global_path.is_file() {
            builder.add_ignore(global_path);
        }
    }

    // 2. Per-directory .agentignore (searched at every depth by the ignore crate)
    builder.add_custom_ignore_filename(".agentignore");
}

fn home_dir() -> Option<PathBuf> {
    std::env::var("HOME")
        .ok()
        .map(PathBuf::from)
        .or_else(|| std::env::var("USERPROFILE").ok().map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::sync::Mutex;

    fn files(root: &Path, rel: &[&str]) -> Vec<PathBuf> {
        rel.iter().map(|r| root.join(r)).collect()
    }

    fn texts(advs: &[crate::AdvisoryMessage]) -> String {
        advs.iter()
            .map(|a| a.content.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_project_without_agentignore_that_walked_noise_is_told_once() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let walked = files(
            dir.path(),
            &["src/lib.rs", "Cargo.lock", "target/debug/x.rs"],
        );
        let seen = Mutex::new(HashSet::new());

        let first = texts(&walk_advisories_with(
            dir.path(),
            true,
            &walked,
            1,
            None,
            &seen,
        ));
        assert!(first.contains("agentignore_missing"), "{first}");
        assert!(
            first.contains("Cargo.lock") && first.contains("target/"),
            "{first}"
        );

        let again = texts(&walk_advisories_with(
            dir.path(),
            true,
            &walked,
            1,
            None,
            &seen,
        ));
        assert!(
            !again.contains("agentignore_missing"),
            "once per project: {again}"
        );
    }

    #[test]
    fn no_noise_or_an_existing_agentignore_means_no_missing_hint() {
        let seen = Mutex::new(HashSet::new());
        let dir = tempfile::tempdir().unwrap();
        let clean = files(dir.path(), &["src/lib.rs"]);
        let t = texts(&walk_advisories_with(
            dir.path(),
            true,
            &clean,
            1,
            None,
            &seen,
        ));
        assert!(
            !t.contains("agentignore_missing"),
            "no evidence, no hint: {t}"
        );

        let with = tempfile::tempdir().unwrap();
        std::fs::write(with.path().join(".agentignore"), "target/\n").unwrap();
        let noisy = files(with.path(), &["Cargo.lock"]);
        let t = texts(&walk_advisories_with(
            with.path(),
            true,
            &noisy,
            1,
            None,
            &seen,
        ));
        assert!(!t.contains("agentignore_missing"), "{t}");

        // A global ~/.agentignore counts as one.
        let global = tempfile::tempdir().unwrap();
        let g = global.path().join(".agentignore");
        std::fs::write(&g, "target/\n").unwrap();
        let t = texts(&walk_advisories_with(
            dir.path(),
            true,
            &noisy,
            1,
            Some(&g),
            &seen,
        ));
        assert!(!t.contains("agentignore_missing"), "{t}");
    }

    #[test]
    fn bypassing_the_filter_never_hints() {
        let seen = Mutex::new(HashSet::new());
        let dir = tempfile::tempdir().unwrap();
        let noisy = files(dir.path(), &["Cargo.lock"]);
        assert!(walk_advisories_with(dir.path(), false, &noisy, 0, None, &seen).is_empty());
    }
}
