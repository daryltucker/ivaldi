//! MCP Protocol Handler
//!
//! Handles JSON-RPC request/response protocol for MCP

use crate::state::ServerState;
use crate::tools;
use crate::tools::middleware::Middleware;
use serde_json::{Value, json};
use std::path::PathBuf;
use tracing::info;

mod targets;
pub(crate) use targets::policy_gate;
use targets::resolve_path_fields;

/// Handle MCP initialize request
pub fn handle_initialize(
    request: &Value,
    state: &ServerState,
) -> Result<ivaldi_core::IvaldiResponse<Value>, String> {
    let params = request.get("params").unwrap_or(&Value::Null);

    // --- SESSION HOOK ---
    let session_id = params
        .get("initializationOptions")
        .and_then(|opts| opts.get("session_id"))
        .and_then(|v| v.as_str());

    // Extract project_root if provided by IDE (e.g., Mahal). It is an explicit
    // instruction, so it becomes `./` and the project root; without it,
    // both stay the process cwd the server was opened in.
    let project_root = params
        .get("initializationOptions")
        .and_then(|opts| opts.get("project_root"))
        .and_then(|v| v.as_str())
        .map(|p| {
            let p = ivaldi_core::util::path::expand_tilde(PathBuf::from(p));
            if p.is_absolute() {
                p
            } else {
                state.get_session().cwd.join(p)
            }
        });
    if let Some(root) = project_root {
        state.set_project_root(root);
    }

    // A named client reattaches (or creates) its session in this project's
    // .ivaldi/session.toml. An unnamed one keeps the fresh in-memory session
    // made at startup — never a shared persisted `default`.
    let attached = match session_id {
        Some(id) => {
            let current = state.get_session();
            state
                .session_manager()
                .lock()
                .expect("session manager mutex poisoned")
                .attach(id, None, &current, true)
        }
        None => Ok(state.get_session()),
    };

    attached
        .map_err(|e| format!("Failed to initialize session: {}", e))
        .map(|session| {
            info!(session_id = %session.id, cwd = ?session.cwd, project_root = ?session.project_root, "Session Attached");
            state.set_session(session.clone());

            let init_data = json!({
                "protocolVersion": "2024-11-05",
                "serverInfo": {
                    "name": "ivaldi-mcp",
                    // `1.1.0` for a clean tagged build, else `1.1.0+<sha>[-dirty]`
                    // (build.rs) — so an agent can tell which build it is talking to.
                    "version": env!("IVALDI_SERVER_VERSION")
                },
                // name .ivaldi/ so history/backups are discoverable without a
                // dedicated tool.
                "instructions": "Ivaldi keeps per-project state in .ivaldi/ at the project root (private, self-ignored by git): journal.jsonl — one JSONL event per tool call that writes a file or runs a command (tool, parameters, target path, checksums; the newest 100 kept) — and backups/ — pre-edit copies for files git does not ignore. A git-ignored file is journaled with hashed parameters and never copied, so undo reports it without restoring. undo steps back one file operation inside the project; commands are events, never undone. Read the journal with read_file/search_code when you need operation history.",
                "capabilities": {
                    "tools": {}
                },
                "session": session
            });

            ivaldi_core::IvaldiResponse {
                content: Some(init_data),
                is_error: false,
                ui_diffs: vec![],
                error: None,
                advisory: vec![],
            }
        })
}

/// Handle MCP tools/list request
pub fn handle_tools_list(
    state: &ServerState,
) -> Result<ivaldi_core::IvaldiResponse<Value>, String> {
    // Return pre-computed JSON from manual, with optional namespace prefixing
    const MANUAL_JSON: &str = include_str!(concat!(env!("OUT_DIR"), "/runtime_manual.json"));
    let mut manual: Value =
        serde_json::from_str(MANUAL_JSON).map_err(|e| format!("Failed to parse manual: {}", e))?;

    if let Some(ns) = state.tool_namespace() {
        let clean_ns = ns.trim_matches('_');
        if let Some(tools) = Some(clean_ns)
            .filter(|ns| !ns.is_empty())
            .and_then(|_| manual.get_mut("tools"))
            .and_then(|t| t.as_array_mut())
        {
            for tool in tools {
                if let Some(new_name) = tool
                    .get("name")
                    .and_then(|n| n.as_str())
                    .map(|s| json!(format!("{}_{}", clean_ns, s)))
                    && let Some(name_ref) = tool.get_mut("name")
                {
                    *name_ref = new_name;
                }
            }
        }
    }

    // Return tools list as IvaldiResponse (formatting happens in main.rs)
    let tools_list = json!({ "tools": manual["tools"] });

    Ok(ivaldi_core::IvaldiResponse {
        content: Some(tools_list),
        is_error: false,
        ui_diffs: vec![],
        error: None,
        advisory: vec![],
    })
}

/// Handle MCP tools/call request
pub async fn handle_tools_call(
    request: &Value,
    state: &ServerState,
    cli_args: &ivaldi_server::Args,
    middleware: &std::sync::Arc<Middleware>,
) -> Result<ivaldi_core::IvaldiResponse<Value>, String> {
    let params = request.get("params").unwrap_or(&Value::Null);
    let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
    let args = params.get("arguments").cloned().unwrap_or(json!({}));

    // Strip namespace prefix if present
    let stripped_name = if let Some(ns) = state.tool_namespace() {
        let clean_ns = ns.trim_matches('_');
        if !clean_ns.is_empty() {
            name.strip_prefix(&(clean_ns.to_string() + "_"))
                .unwrap_or(name)
        } else {
            name
        }
    } else {
        name
    };

    // --- CONVERSATION TRACKING ---
    // Priority: CLI args > ENV vars > IDE metadata
    let ide_conversation_id = params
        .get("_meta")
        .and_then(|meta| {
            meta.get("conversation_id")
                .or_else(|| meta.get("antigravity.google/conversation_id"))
        })
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let conversation_id = cli_args.conversation_id.clone().or(ide_conversation_id);
    let conversation_mode = cli_args.conversation_mode;

    // Track conversation in session if provided
    if let Some(conv_id) = &conversation_id {
        let session = state.get_session();
        let mut manager = state
            .session_manager()
            .lock()
            .expect("session manager mutex poisoned");
        let _ = manager.track_conversation(&session.id, conv_id, conversation_mode);
    }

    // Log tool execution start
    let start_time = std::time::Instant::now();

    // Resolve EVERY path field against `./`, inside the ceiling. Tools
    // then only ever see absolute, checked paths. A refusal stops the call
    // here, before any policy, middleware or tool code runs.
    let mut args = args;
    let resolved = match resolve_path_fields(stripped_name, &state.scope(), &mut args) {
        Ok(r) => r,
        Err(e) => {
            let mut response = ivaldi_core::IvaldiResponse::from_error(e);
            response
                .advisory
                .push(ivaldi_core::AdvisoryMessage::tool_warn(
                    "Relative paths resolve against ./ (where the client was opened, or the directory session_init named). Paths outside the root are refused, not searched for elsewhere.",
                ));
            return Ok(response);
        }
    };
    let path_buf = resolved.primary.clone();

    info!("Executing tool: {} → {}", name, path_buf.display());

    // --- POLICY GATE (Cedar) ---
    // Heuristics are opinions; policy is a gate. The engine carries a
    // permit-all base policy, so behaviour is unchanged unless the user
    // ships `forbid` rules in .cedar files. Enforced for file-mutating
    // tools; run_command has its own finer-grained gate in tools/cli.rs
    // (Action::"exec" on Command::"<name>"); observation stays ungated.
    const GATED_TOOLS: [&str; 7] = [
        "write_file",
        "edit_file",
        "edit_files",
        "toggle_checkbox",
        "append_to_section",
        "rename_symbol",
        "undo",
    ];
    // Every file the call touches is gated, not just a top-level `path`:
    // edit_files has none, so its edits used to be checked against the cwd
    // and a `forbid` on a specific file never fired for a batch.
    if GATED_TOOLS.contains(&stripped_name)
        && let Some(refusal) = policy_gate(state, stripped_name, &resolved.targets)
    {
        return Ok(refusal);
    }

    // Wrap closure
    let state_clone = state.clone();
    let tool_future_closure = || async move {
        match tools::execute_tool(stripped_name, args.clone(), &state_clone).await {
            Ok(val) => {
                serde_json::from_value::<ivaldi_core::IvaldiResponse<serde_json::Value>>(val)
                    .unwrap_or_else(|e| {
                        ivaldi_core::IvaldiResponse::from_error(
                            ivaldi_core::error::IvaldiError::Internal(format!(
                                "Serialization error: {}",
                                e
                            )),
                        )
                    })
            }
            // A bad argument or an unknown tool is the agent's to fix and
            // is reported as `invalid_arg`; only a failure inside the tool
            // is `internal_error`. Both used to be `internal_error`, so a
            // typo in a field name read like a server crash.
            Err(tools::ToolError::InvalidArgs(m)) => ivaldi_core::IvaldiResponse::from_error(
                ivaldi_core::error::IvaldiError::InvalidArgument(m),
            )
            .with_hint(
                "Nothing ran. Check the served schema (tools/list) for the exact field names.",
            ),
            Err(tools::ToolError::NotFound(m)) => ivaldi_core::IvaldiResponse::from_error(
                ivaldi_core::error::IvaldiError::InvalidArgument(format!("Tool not found: {}", m)),
            ),
            Err(tools::ToolError::Execution(m)) => ivaldi_core::IvaldiResponse::from_error(
                ivaldi_core::error::IvaldiError::Internal(m),
            ),
        }
    };

    let arguments = &request["params"]["arguments"];
    let mut response = tools::middleware::intercept_and_execute(
        middleware,
        name,
        path_buf,
        arguments,
        tool_future_closure,
    )
    .await;
    state.touch_session();

    // Session diff mode: the human/UI diff copy (`ui_diffs`, MCP audience
    // (`ui_diffs`, MCP audience "user") is unconditional; this governs the
    // AGENT-addressed copy. Core attaches it when heuristics fired
    // (`heuristic`, the default); `always` widens, `never` drops.
    {
        use ivaldi_core::mutate::{DIFF_ADVISORY_REF, agent_diff_advisory};
        use ivaldi_core::session::types::DiffMode;
        let mode = state.get_session().metadata.diffs;
        match mode {
            DiffMode::Never => response
                .advisory
                .retain(|a| a.reference.as_deref() != Some(DIFF_ADVISORY_REF)),
            DiffMode::Always => {
                let already = response
                    .advisory
                    .iter()
                    .any(|a| a.reference.as_deref() == Some(DIFF_ADVISORY_REF));
                if !already && !response.ui_diffs.is_empty() {
                    response
                        .advisory
                        .push(agent_diff_advisory(&response.ui_diffs));
                }
            }
            DiffMode::Heuristic => {}
        }
    }

    // Log tool completion
    let duration = start_time.elapsed();
    info!(
        tool = name,
        duration_ms = duration.as_millis(),
        "Tool completed"
    );

    // Return the raw IvaldiResponse (formatting happens in main.rs)
    Ok(response)
}
