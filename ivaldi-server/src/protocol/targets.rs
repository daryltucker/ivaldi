//! Which paths a tool call touches, and the Cedar gate over them.

use crate::state::ServerState;
use serde_json::Value;
use std::path::PathBuf;

/// What [`resolve_path_fields`] found.
pub(super) struct ResolvedPaths {
    /// The call's main path (its `path`, else `./`) — logs and middleware.
    pub(super) primary: PathBuf,
    /// Every file path the call touches — the policy gate checks each.
    pub(super) targets: Vec<PathBuf>,
}

/// Tools whose `path` defaults to "." — given `./` explicitly, so the default
/// means the session's `./`, not the server process's cwd.
const DEFAULT_PATH_TOOLS: [&str; 7] = [
    "list_dir",
    "find_files",
    "analyze_dir",
    "tree",
    "slice_codebase",
    "trace_symbol",
    "search_text",
];

/// The Cedar gate for one action over every path it will touch. `Some` is
/// the refusal to return; `None` means every target is permitted. Shared by
/// the pre-dispatch gate (the paths named in the arguments) and by
/// rename_symbol, whose file set is only known after planning.
pub(crate) fn policy_gate(
    state: &ServerState,
    action: &str,
    targets: &[PathBuf],
) -> Option<ivaldi_core::IvaldiResponse<Value>> {
    for target in targets {
        // Escape so arbitrary paths always form a valid Cedar entity id.
        let resource = target
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let verdict = state.policy_engine().check(
            "Agent::\"mcp\"",
            &format!("Action::\"{}\"", action),
            &format!("Resource::\"{}\"", resource),
        );
        let allowed = match verdict {
            Ok(v) => v,
            // A gate that cannot evaluate fails closed, with the reason.
            // Same code as a refusal: to the agent both mean "policy said
            // no", and the docs promise `policy_deny` with the
            // `cedar-denied` context for both.
            Err(e) => {
                let mut response = ivaldi_core::IvaldiResponse::from_error(
                    ivaldi_core::error::IvaldiError::PolicyDenied(format!(
                        "policy evaluation failed (failing closed): {}",
                        e
                    )),
                )
                .with_context(serde_json::json!({ "policy": "cedar-denied" }));
                response
                    .advisory
                    .push(ivaldi_core::AdvisoryMessage::tool_warn(
                        "Policy engine could not evaluate this request; the operation was refused. Check .cedar policy files.",
                    ));
                return Some(response);
            }
        };
        if !allowed {
            let mut response = ivaldi_core::IvaldiResponse::from_error(
                ivaldi_core::error::IvaldiError::PolicyDenied(format!(
                    "action '{}' on '{}' is forbidden",
                    action,
                    target.display()
                )),
            )
            .with_context(serde_json::json!({ "policy": "cedar-denied" }));
            response
                .advisory
                .push(ivaldi_core::AdvisoryMessage::tool_warn(format!(
                    "A Cedar `forbid` rule denied {} on {}. Policies load from the project's .ivaldi/policies/ (or configured policy dir).",
                    action,
                    target.display()
                )));
            return Some(response);
        }
    }
    None
}

/// Resolve every path-bearing argument in place through the one resolver
/// ([`PathScope`]): `path`, `paths[]`, `edits[].path`, and the `cwd` /
/// `project_root` of run_command, session_init and git_read. Before this only
/// a top-level `path` was resolved — `edits[].path` and `paths[]` were read
/// raw against the server's cwd, and git paths arrived in a form git2 could
/// not match.
pub(super) fn resolve_path_fields(
    tool: &str,
    scope: &ivaldi_core::session::PathScope,
    args: &mut Value,
) -> Result<ResolvedPaths, ivaldi_core::error::IvaldiError> {
    let resolve = |v: &mut Value| -> Result<Option<PathBuf>, ivaldi_core::error::IvaldiError> {
        match v.as_str() {
            Some(s) => {
                let p = scope.resolve(std::path::Path::new(s))?;
                *v = Value::String(p.to_string_lossy().to_string());
                Ok(Some(p))
            }
            None => Ok(None),
        }
    };

    let mut targets = Vec::new();
    let Some(obj) = args.as_object_mut() else {
        return Ok(ResolvedPaths {
            primary: scope.cwd().to_path_buf(),
            targets: vec![scope.cwd().to_path_buf()],
        });
    };

    if DEFAULT_PATH_TOOLS.contains(&tool) && !obj.contains_key("path") {
        obj.insert(
            "path".into(),
            Value::String(scope.cwd().to_string_lossy().to_string()),
        );
    }

    let mut primary = None;
    if let Some(v) = obj.get_mut("path") {
        primary = resolve(v)?;
        targets.extend(primary.clone());
    }
    if let Some(Value::Array(paths)) = obj.get_mut("paths") {
        for v in paths {
            targets.extend(resolve(v)?);
        }
    }
    if let Some(Value::Array(edits)) = obj.get_mut("edits") {
        for edit in edits {
            if let Some(v) = edit.get_mut("path") {
                targets.extend(resolve(v)?);
            }
        }
    }
    for key in ["cwd", "project_root"] {
        if let Some(v) = obj.get_mut(key) {
            resolve(v)?;
        }
    }

    let primary = primary.unwrap_or_else(|| scope.cwd().to_path_buf());
    if targets.is_empty() {
        targets.push(primary.clone());
    }
    Ok(ResolvedPaths { primary, targets })
}
