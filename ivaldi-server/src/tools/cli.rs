use crate::state::ServerState;
use ivaldi_core::advisory::AdvisoryMessage;
use ivaldi_core::execution::CommandRunner;
use ivaldi_core::response::IvaldiResponse;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Arguments for the `run_command` tool. The served schema is the twin in
/// `build_annotations.rs` (the server crate cannot schema itself at build
/// time); keep the two identical.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunCommandArgs {
    /// The program to execute (e.g. "git", "ls")
    pub command: String,
    /// Arguments to pass to the program
    pub args: Vec<String>,
    /// One-line, human-readable summary of what this invocation does and
    /// why (e.g. "List failing tests in ivaldi-core"). Required and
    /// non-blank: it is what the operator sees for this call in their
    /// UI/logs, and the journal records it with the command.
    pub description: String,
    /// Working directory (optional, defaults to project root)
    pub cwd: Option<String>,
    /// Timeout in milliseconds (default 30000)
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema, Default)]
pub struct RunCommandResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

/// Record the run as an `exec` event in the project journal: command,
/// arguments, working directory, description and exit code (null when it
/// never ran or timed out). Commands are events, never undoable — the
/// journal is the account of what happened, bash's effects are bash's.
fn journal_exec(
    journal: &ivaldi_core::undo::Journal,
    args: &RunCommandArgs,
    cwd: &std::path::Path,
    exit_code: Option<i32>,
    error: Option<&str>,
) {
    use ivaldi_core::undo::types::{ActionType, JournalEntry};
    let mut entry = JournalEntry::new(ActionType::Exec, cwd.to_path_buf());
    entry.actor = Some("agent-mcp".to_string());
    entry.tool = Some("run_command".to_string());
    entry.params = Some(serde_json::json!({
        "command": args.command,
        "args": args.args,
        "cwd": cwd.display().to_string(),
        "description": args.description,
        "timeout_ms": args.timeout_ms,
        "exit_code": exit_code,
        "error": error,
    }));
    if let Err(e) = journal.append(&entry) {
        tracing::warn!("run_command: journal append failed: {}", e);
    }
}

pub async fn run_command(
    args: RunCommandArgs,
    state: &ServerState,
    journal: &ivaldi_core::undo::Journal,
) -> anyhow::Result<IvaldiResponse<RunCommandResult>> {
    // 0. The description is the operator's line for this call; the type
    // requires it and a blank one is no description.
    if args.description.trim().is_empty() {
        return Ok(IvaldiResponse::from_error(
            ivaldi_core::error::IvaldiError::InvalidArgument(
                "run_command: `description` must be a non-empty one-line summary of what the command does and why".into(),
            ),
        ));
    }

    // 1. Resolve CWD: the session's `./` unless the call names one. A named
    // `cwd` arrives already resolved and checked against the ceiling
    // (protocol::resolve_path_fields). The ceiling binds where the program
    // STARTS — not what it does; a shell can still `cd /`. Hard containment
    // for run_command is the opt-in bubblewrap isolation mode.
    let cwd = args
        .cwd
        .as_deref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| state.get_session().cwd);

    // 2. Policy Check
    // Principal: "Agent" (static for now)
    // Action: "exec" (could differentiate read/write later)
    // Resource: The command name itself
    // A gate that cannot evaluate fails closed with the same code as a
    // refusal, as every file-tool gate does.
    // Escaped like the file gate's paths, so any command name forms a valid
    // Cedar entity id (an unescaped `"` used to fail every call).
    let command_id = args.command.replace('\\', "\\\\").replace('"', "\\\"");
    let allowed = match state.policy_engine().check(
        "Entity::\"Agent\"",
        "Action::\"exec\"",
        &format!("Command::\"{}\"", command_id),
    ) {
        Ok(allowed) => allowed,
        Err(e) => {
            return Ok(
                IvaldiResponse::from_error(ivaldi_core::error::IvaldiError::PolicyDenied(format!(
                    "policy evaluation failed (failing closed): {}",
                    e
                )))
                .with_context(serde_json::json!({ "policy": "cedar-denied" })),
            );
        }
    };

    if !allowed {
        // The one policy code every gate shares (`policy_deny`), with the
        // `cedar-denied` context the docs promise; `-32003` was this path's
        // private spelling and no doc or other gate used it.
        return Ok(
            IvaldiResponse::from_error(ivaldi_core::error::IvaldiError::PolicyDenied(format!(
                "execution of command '{}' is restricted by security policy",
                args.command
            )))
            .with_context(serde_json::json!({ "policy": "cedar-denied" })),
        );
    }

    // 3. Execution
    let config = state.config().safety.clone();
    let runner = CommandRunner::new(config);
    let timeout = args.timeout_ms.unwrap_or(30000);

    // Run with timeout protection via CommandRunner which uses tokio::timeout
    match runner
        .run_capture(&args.command, &args.args, &cwd, timeout)
        .await
    {
        Ok((stdout, stderr, code)) => {
            journal_exec(journal, &args, &cwd, Some(code), None);
            let result = RunCommandResult {
                stdout,
                stderr,
                exit_code: code,
            };

            // Generate advisory if stderr has content
            // Downgrade to Info when exit_code == 0 (benign stderr like `time` output)
            let mut advisories = Vec::new();
            if !result.stderr.is_empty() {
                if result.exit_code == 0 {
                    advisories.push(AdvisoryMessage::tool_info(serde_json::json!({
                        "stderr": result.stderr,
                        "message": "Command wrote to stderr (exit 0 - informational)"
                    })));
                } else {
                    advisories.push(AdvisoryMessage::tool_warn(serde_json::json!({
                        "stderr": result.stderr,
                        "message": "Command wrote to stderr"
                    })));
                }
            }

            // Buffering Heuristic (Advisory channel)
            if (args.command.contains("python") || args.args.iter().any(|a| a.ends_with(".py")))
                && result.stdout.is_empty()
                && result.exit_code == 0
            {
                advisories.push(AdvisoryMessage::tool_info(serde_json::json!({
                    "suggestion": "Empty output detected from Python script. If you expected output, ensure stdout is flushed or run python with '-u' for unbuffered output."
                })));
            }

            let mut response = IvaldiResponse::success(result).with_advisories(advisories);
            // Operator visibility (queue Q-12): a user-audience line naming
            // what ran and why. `ui_diffs` is the user-addressed content
            // channel (MCP annotations.audience: ["user"]), not only diffs.
            response.ui_diffs.push(format!(
                "$ {} {}  — {}",
                args.command,
                args.args.join(" "),
                args.description
            ));
            Ok(response)
        }
        Err(e) => {
            // Could be timeout or spawn fail — still an event.
            journal_exec(journal, &args, &cwd, None, Some(&e.to_string()));
            Ok(IvaldiResponse::error(
                "execution_failed",
                format!("Command execution failed: {}", e),
            ))
        }
    }
}
