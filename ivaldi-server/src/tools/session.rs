use crate::state::ServerState;
use crate::tools::ToolError;
use ivaldi_core::response::IvaldiResponse;
use ivaldi_core::session::types::{
    Session, SessionGetArgs, SessionInitArgs, SessionListArgs, SessionUpdateArgs,
};
// use serde_json::{json, Value};

pub fn session_init(
    args: SessionInitArgs,
    state: &ServerState,
) -> Result<IvaldiResponse<Session>, ToolError> {
    // 1. Attach (or create) the named session. `args.cwd` arrived resolved
    // and checked against the ceiling (protocol::resolve_path_fields); it
    // becomes `./`. `auto_create: false` refuses an unknown id.
    let current = state.get_session();
    let mut manager = state
        .session_manager()
        .lock()
        .map_err(|e: std::sync::PoisonError<_>| ToolError::Execution(e.to_string()))?;

    let session = manager
        .attach(&args.id, args.cwd, &current, args.auto_create)
        .map_err(|e: anyhow::Error| ToolError::Execution(e.to_string()))?;

    // 2. Update Server State (Context Switch)
    state.set_session(session.clone());

    // 3. Return session info
    Ok(IvaldiResponse::success(session))
}

pub fn session_list(
    _args: SessionListArgs,
    state: &ServerState,
) -> Result<IvaldiResponse<Vec<Session>>, ToolError> {
    let manager = state
        .session_manager()
        .lock()
        .map_err(|e: std::sync::PoisonError<_>| ToolError::Execution(e.to_string()))?;
    let sessions = manager.list();
    Ok(IvaldiResponse::success(sessions))
}

pub fn session_get(
    args: SessionGetArgs,
    state: &ServerState,
) -> Result<IvaldiResponse<Session>, ToolError> {
    // If ID provided, get from manager. If not, get current.
    if let Some(id) = args.id {
        let manager = state
            .session_manager()
            .lock()
            .map_err(|e: std::sync::PoisonError<_>| ToolError::Execution(e.to_string()))?;
        let session = manager.get(&id).ok_or_else(|| {
            ToolError::NotFound(format!(
                "Session '{}' is not a named session of this project",
                id
            ))
        })?;
        return Ok(IvaldiResponse::success(session));
    }

    // Get current (always present: the process cwd from startup). The
    // served build identity rides along so a live session can tell which
    // server it is talking to without a fresh `initialize`.
    Ok(IvaldiResponse::success(state.get_session()).with_advisory(
        ivaldi_core::AdvisoryMessage::tool_info(serde_json::json!({
            "server_version": env!("IVALDI_SERVER_VERSION"),
            "note": "serverInfo.version of this running server (crate version alone for a clean tagged build, else +<sha>[-dirty]).",
        })),
    ))
}

pub fn session_update(
    args: SessionUpdateArgs,
    state: &ServerState,
) -> Result<IvaldiResponse<Session>, ToolError> {
    // Updates the current session; saving it makes it named (only
    // session_init and session_update persist).
    let current = state.get_session();

    let mut manager = state
        .session_manager()
        .lock()
        .map_err(|e: std::sync::PoisonError<_>| ToolError::Execution(e.to_string()))?;

    // 1. The stored copy if it is already named (another process may have
    // touched it), else the in-memory current session.
    let mut session = manager.get(&current.id).unwrap_or(current);

    // 2. Apply updates
    if let Some(label) = args.label {
        session.metadata.label = Some(label);
    }

    if let Some(add_tags) = args.add_tags {
        for tag in add_tags {
            if !session.metadata.tags.contains(&tag) {
                session.metadata.tags.push(tag);
            }
        }
    }

    if let Some(remove_tags) = args.remove_tags {
        session.metadata.tags.retain(|t| !remove_tags.contains(t));
    }

    if let Some(diffs) = args.diffs {
        session.metadata.diffs = diffs;
    }
    session.last_active = chrono::Utc::now();

    // 3. Save
    manager
        .update_session(session.clone())
        .map_err(|e: anyhow::Error| ToolError::Execution(e.to_string()))?;

    // 4. Update local state copy
    state.set_session(session.clone());

    Ok(IvaldiResponse::success(session))
}
