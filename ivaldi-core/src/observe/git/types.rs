use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::error::IvaldiError;

/// Arguments for the git_read tool
///
/// **Behavior**: Read-only access to the project's git history through
/// Ivaldi's own git methods (never a shell). One `action` per call; the
/// other fields are that action's arguments.
///
/// **Actions and their arguments**:
/// - `blame` — `path` (required), `lines` (optional `[from, to]`).
/// - `log` — `path` (optional pathspec filter), `limit` (default 50), `since` (optional: `1w`, `1d`, or an ISO timestamp).
/// - `diff` — `from` (required: branch, tag or commit), `to` (default `HEAD`), `path` (optional), `stat_only` (default false).
/// - `search` — `query` (required regex over commit messages), `path` (optional), `limit` (default 50).
/// - `raw` — `args` (required): one read-only git subcommand run in the project repository: `blame`, `cat-file`, `count-objects`, `describe`, `diff`, `for-each-ref`, `grep`, `log`, `ls-files`, `ls-tree`, `merge-base`, `name-rev`, `rev-list`, `rev-parse`, `shortlog`, `show`, `show-ref`, `status`. `args` starts with the subcommand; global options (`-C`, `-c`, `--git-dir`, …) and options that write files or run programs (`--output`, `-O`, `--ext-diff`, `--textconv`, `--filters`, `--exec…`, including abbreviations) are refused before anything runs.
///
/// A field another action needs is refused as `invalid_arg` naming the
/// action and the field; the schema lists only `action` as required
/// because the requirement depends on the action.
///
/// **Safety**: Read-only. Does not modify the repository state; `raw` refuses anything that could.
///
/// **Usage**: Use to understand the evolution of code, find when a bug was introduced, or compare implementations across versions.
#[derive(Debug, Serialize, Deserialize, JsonSchema, Clone)]
#[serde(deny_unknown_fields)]
pub struct GitReadArgs {
    /// Which read to perform.
    pub action: GitActionKind,

    /// `blame`: the file (required). `log`/`diff`/`search`: an optional
    /// pathspec filter. Relative paths resolve against `./` like every
    /// other tool path; the result is made repository-relative for git.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,

    /// `blame`: optional `[from, to]` line range (1-indexed, inclusive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<usize>>,

    /// `log`/`search`: maximum entries (default 50).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,

    /// `log`: only commits after this point — `1w`, `1d`, or an ISO timestamp.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,

    /// `diff`: the base — a branch, tag or commit (required for `diff`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,

    /// `diff`: the target (default `HEAD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,

    /// `diff`: return the stat summary only (default false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat_only: Option<bool>,

    /// `search`: regex over commit messages (required for `search`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,

    /// `raw`: the git subcommand and its arguments (required for `raw`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,

    /// Optional: Override project root for git operations.
    /// If omitted, uses session's project_root from MCP initialize.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_root: Option<PathBuf>,
}

/// The read `git_read` performs.
#[derive(Debug, Serialize, Deserialize, JsonSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GitActionKind {
    Blame,
    Log,
    Diff,
    Search,
    Raw,
}

impl GitActionKind {
    fn name(self) -> &'static str {
        match self {
            GitActionKind::Blame => "blame",
            GitActionKind::Log => "log",
            GitActionKind::Diff => "diff",
            GitActionKind::Search => "search",
            GitActionKind::Raw => "raw",
        }
    }
}

/// A fully-checked git action: every field the action needs is present.
///
/// The wire shape is the flat `GitReadArgs` (one object, `action` plus
/// optional fields — exactly what the served schema says, so unknown
/// fields can be refused). The per-action requirements are enforced here,
/// with a message naming the action and the field, instead of serde's
/// `missing field` for a field the schema never marked required.
#[derive(Debug, Clone)]
pub enum GitAction {
    Blame {
        path: PathBuf,
        lines: Option<Vec<usize>>,
    },
    Log {
        path: Option<PathBuf>,
        limit: usize,
        since: Option<String>,
    },
    Diff {
        from: String,
        to: String,
        path: Option<PathBuf>,
        stat_only: bool,
    },
    Search {
        query: String,
        path: Option<PathBuf>,
        limit: usize,
    },
    Raw {
        args: Vec<String>,
    },
}

const DEFAULT_LIMIT: usize = 50;

fn required<T>(
    value: Option<T>,
    action: GitActionKind,
    field: &str,
    what: &str,
) -> Result<T, IvaldiError> {
    value.ok_or_else(|| {
        IvaldiError::InvalidArgument(format!(
            "git_read action \"{}\" requires `{}` ({})",
            action.name(),
            field,
            what
        ))
    })
}

impl GitReadArgs {
    /// The checked action, or `invalid_arg` naming what the action lacks.
    pub fn into_action(self) -> Result<GitAction, IvaldiError> {
        let action = self.action;
        Ok(match action {
            GitActionKind::Blame => GitAction::Blame {
                path: required(self.path, action, "path", "the file to blame")?,
                lines: self.lines,
            },
            GitActionKind::Log => GitAction::Log {
                path: self.path,
                limit: self.limit.unwrap_or(DEFAULT_LIMIT),
                since: self.since,
            },
            GitActionKind::Diff => GitAction::Diff {
                from: required(
                    self.from,
                    action,
                    "from",
                    "the base: a branch, tag or commit; `to` defaults to HEAD",
                )?,
                to: self.to.unwrap_or_else(|| "HEAD".to_string()),
                path: self.path,
                stat_only: self.stat_only.unwrap_or(false),
            },
            GitActionKind::Search => GitAction::Search {
                query: required(self.query, action, "query", "a regex over commit messages")?,
                path: self.path,
                limit: self.limit.unwrap_or(DEFAULT_LIMIT),
            },
            GitActionKind::Raw => GitAction::Raw {
                args: required(
                    self.args,
                    action,
                    "args",
                    "the git subcommand and its arguments",
                )?,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(v: serde_json::Value) -> Result<GitReadArgs, serde_json::Error> {
        serde_json::from_value(v)
    }

    #[test]
    fn actions_deserialize_and_check_their_requirements() {
        let log = parse(serde_json::json!({ "action": "log" }))
            .unwrap()
            .into_action()
            .unwrap();
        assert!(matches!(log, GitAction::Log { limit: 50, .. }));

        let blame = parse(serde_json::json!({ "action": "blame", "path": "src/main.rs" }))
            .unwrap()
            .into_action()
            .unwrap();
        assert!(matches!(blame, GitAction::Blame { .. }));

        let diff = parse(serde_json::json!({ "action": "diff", "from": "v1" }))
            .unwrap()
            .into_action()
            .unwrap();
        assert!(matches!(diff, GitAction::Diff { to, .. } if to == "HEAD"));
    }

    #[test]
    fn a_missing_per_action_field_names_the_action_and_the_field() {
        let err = parse(serde_json::json!({ "action": "diff" }))
            .unwrap()
            .into_action()
            .unwrap_err();
        assert_eq!(err.code(), "invalid_arg");
        let msg = err.to_string();
        assert!(msg.contains("diff") && msg.contains("`from`"), "{msg}");

        let err = parse(serde_json::json!({ "action": "blame" }))
            .unwrap()
            .into_action()
            .unwrap_err();
        assert!(err.to_string().contains("`path`"));
    }

    #[test]
    fn an_unknown_field_is_refused() {
        // `max_count` is not a git_read argument; it used to be dropped.
        let err = parse(serde_json::json!({ "action": "log", "max_count": 3 })).unwrap_err();
        assert!(err.to_string().contains("max_count"), "{err}");
    }
}
