//! `git_read` action `raw`: allowlisted read-only git subcommands only.

use crate::IvaldiResponse;
use serde_json::Value;

/// Subcommands `raw` may run: ones that only read. Anything else — and every
/// subcommand that reads in one form but writes in another (`branch`, `tag`,
/// `stash`, `remote`, `config`, `reflog`, `worktree`) — is refused.
const RAW_READ_SUBCOMMANDS: [&str; 18] = [
    "blame",
    "cat-file",
    "count-objects",
    "describe",
    "diff",
    "for-each-ref",
    "grep",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "name-rev",
    "rev-list",
    "rev-parse",
    "shortlog",
    "show",
    "show-ref",
    "status",
];

/// Options refused anywhere in the argument list: each writes a file or runs
/// a program even under a read subcommand (`log --output=F` writes F;
/// `grep -O<cmd>` runs cmd; ext-diff / textconv / filters run configured
/// commands; `--exec`/`--upload-pack`/`--receive-pack` name programs).
/// Arguments after `--` are paths and are still checked: refusing a path
/// that looks like one of these is cheaper than reasoning about it.
fn raw_forbidden_option(arg: &str) -> bool {
    const FORBIDDEN_LONG: [&str; 8] = [
        "--output",
        "--open-files-in-pager",
        "--ext-diff",
        "--textconv",
        "--filters",
        "--exec",
        "--upload-pack",
        "--receive-pack",
    ];
    if let Some(name) = arg
        .strip_prefix("--")
        .map(|_| arg.split('=').next().unwrap_or(arg))
    {
        // git accepts unambiguous abbreviations of long options (`--out=F`
        // is `--output=F`), so a prefix of a forbidden name is refused too.
        // Cost: a harmless prefix such as `--text` is refused (use `-a`).
        return name.len() > 2
            && FORBIDDEN_LONG
                .iter()
                .any(|f| f.starts_with(name) || name.starts_with(f));
    }
    // Short options may be bundled (`-iO<cmd>` is grep's open-in-pager), so
    // any short-option cluster carrying `O` is refused.
    arg.starts_with('-') && arg.len() > 1 && arg[1..].contains('O')
}

/// Why `raw` refuses these arguments, or `None` if they may run.
fn raw_refusal(args: &[String]) -> Option<String> {
    let Some(sub) = args.first() else {
        return Some("raw needs a git subcommand".into());
    };
    if sub.starts_with('-') {
        // Global options retarget or reconfigure git itself: `-C <dir>`,
        // `-c core.fsmonitor=<cmd>`, `--git-dir`, `--exec-path`, `-p`.
        return Some(format!(
            "global git option '{}' is not allowed; raw runs `git <subcommand> …` in the project root",
            sub
        ));
    }
    if !RAW_READ_SUBCOMMANDS.contains(&sub.as_str()) {
        return Some(format!(
            "'{}' is not a read-only subcommand; raw allows: {}",
            sub,
            RAW_READ_SUBCOMMANDS.join(", ")
        ));
    }
    args.iter().find(|a| raw_forbidden_option(a)).map(|a| {
        format!(
            "option '{}' writes a file or runs a program and is not allowed in raw",
            a
        )
    })
}

/// `raw`: a read-only git subcommand, run in the repository's work tree.
///
/// `git_read` is documented read-only, and `raw` used to pass any argv to
/// git — checkout, reset --hard, push — outside every policy gate. Now:
/// allowlisted read subcommands only (`raw_refusal`), and git itself is told
/// to stay read-only, because repository config can make even a read run a
/// program or write (`core.fsmonitor` on status/diff; `status` refreshing the
/// index; an external diff driver; a pager).
pub fn git_raw_sync(args: Vec<String>, repo_root: &std::path::Path) -> IvaldiResponse<Value> {
    use crate::error::IvaldiError;
    use crate::util::process::ProcessGuard;
    use std::process::{Command, Stdio};

    if let Some(reason) = raw_refusal(&args) {
        return IvaldiResponse::from_error(IvaldiError::InvalidArgument(format!(
            "git_read raw refused: {}. Nothing was run.",
            reason
        )));
    }

    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_root)
        .args(["--no-pager", "--no-optional-locks"])
        .args(["-c", "core.fsmonitor=false", "-c", "diff.external="])
        .args(&args);
    // Not `git log` reading env-configured editors/pagers either.
    cmd.env("GIT_PAGER", "cat").env_remove("GIT_EXTERNAL_DIFF");
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let pg = match ProcessGuard::spawn(&mut cmd) {
        Ok(p) => p,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };

    let output = match pg.wait_with_output() {
        Ok(o) => o,
        Err(e) => return IvaldiResponse::from_error(IvaldiError::Io(e)),
    };

    IvaldiResponse::success(serde_json::json!({
        "status": "completed",
        "exit_code": output.status.code(),
        "stdout": String::from_utf8_lossy(&output.stdout),
        "stderr": String::from_utf8_lossy(&output.stderr)
    }))
}
