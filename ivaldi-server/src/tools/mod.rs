pub mod cli;
pub mod middleware;
pub mod session;

use ivaldi_core::list::{FsLister, ListDirArgs, Lister};
use ivaldi_core::mutate::{
    AppendToSectionArgs, EditFileArgs, Mutator, RenameSymbolArgs, ToggleCheckboxArgs, WriteFileArgs,
};
use ivaldi_core::navigate::{FindFilesArgs, FsNavigator, Navigator};
#[cfg(target_os = "linux")]
use ivaldi_core::observe::ReadSyslogsArgs;
use ivaldi_core::observe::{
    AnalyzeDirArgs, AnalyzeFileArgs, Analyzer, FsObserver, GitReadArgs, Observer, ReadFileArgs,
    ReadFilesArgs, SearchCodeArgs, SearchTextArgs, SliceCodebaseArgs, TraceSymbolArgs,
};
use ivaldi_core::session::types::{
    SessionGetArgs, SessionInitArgs, SessionListArgs, SessionUpdateArgs,
};
use ivaldi_core::undo::{Journal, UndoArgs, Undoer};
use serde_json::Value;

/// Serialize a tool response to JSON, mapping failure into ToolError instead of panicking.
fn respond<T: serde::Serialize>(response: T) -> Result<serde_json::Value, ToolError> {
    serde_json::to_value(response)
        .map_err(|e| ToolError::Execution(format!("Response serialization failed: {}", e)))
}

/// The project journal: always `<project_root>/.ivaldi/journal.jsonl`.
/// Each mutating tool used to walk up from its own target to find a root, so
/// one session scattered journals across directories, and undo — walking from
/// a different anchor — reported "nothing to undo" while the edit stood
/// (both observed before journals were pinned to the project root).
fn project_journal(
    state: &crate::state::ServerState,
) -> Result<(std::path::PathBuf, Journal), ToolError> {
    let root = state.get_session().project_root;
    let journal = Journal::for_project(&root)
        .map_err(|e| ToolError::Execution(format!("Journal error: {}", e)))?;
    Ok((root, journal))
}

/// Parse a tool's arguments. Every args struct is `deny_unknown_fields`,
/// so a misspelled or renamed key is refused here — naming the tool, the
/// key, and the accepted keys (serde's own message) — before anything
/// runs. It used to be dropped silently: `prevew: true` wrote for real
///.
fn parse<T: serde::de::DeserializeOwned>(tool: &str, args: Value) -> Result<T, ToolError> {
    serde_json::from_value(args).map_err(|e| ToolError::InvalidArgs(format!("{}: {}", tool, e)))
}

/// A unified error type for tool execution
#[derive(Debug, thiserror::Error)]
pub enum ToolError {
    #[error("Tool not found: {0}")]
    NotFound(String),
    #[error("Invalid arguments: {0}")]
    InvalidArgs(String),
    #[error("Execution failed: {0}")]
    Execution(String),
}

/// Execute a tool by name (Requires State for Session tools)
pub async fn execute_tool(
    name: &str,
    args: Value,
    state: &crate::state::ServerState,
) -> Result<Value, ToolError> {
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
    match stripped_name {
        "find_files" => {
            let mut args: FindFilesArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            if state.config().enable_gitignore && !args.enable_gitignore {
                args.enable_gitignore = true;
            }

            let response = FsNavigator::find_files(args);
            respond(response)
        }
        "read_files" => {
            let mut args: ReadFilesArgs = parse(stripped_name, args)?;
            for p in &mut args.paths {
                *p = ivaldi_core::util::path::expand_tilde(&p);
            }
            let response = FsObserver::read_files(args);
            respond(response)
        }
        "read_file" => {
            let mut args: ReadFileArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);
            let response = FsObserver::read_file(args);
            respond(response)
        }
        "list_dir" => {
            let mut args: ListDirArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            if state.config().enable_gitignore && !args.enable_gitignore {
                args.enable_gitignore = true;
            }

            let response = FsLister::list_dir(args);
            respond(response)
        }
        "run_command" => {
            let args: cli::RunCommandArgs = parse(stripped_name, args)?;
            // A command is a journal event like a write is.
            let (_root, journal) = project_journal(state)?;
            let response = cli::run_command(args, state, &journal)
                .await
                .map_err(|e| ToolError::Execution(e.to_string()))?;
            respond(response)
        }
        "write_file" => {
            let mut args: WriteFileArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let (root, journal) = project_journal(state)?;

            let response = Mutator::write_file(&root, args, &journal);
            respond(response)
        }
        "edit_file" => {
            let mut args: EditFileArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let (root, journal) = project_journal(state)?;

            // Direct await, no nested runtime!
            let response = Mutator::edit_file(&root, args, &journal).await;

            respond(response)
        }
        "edit_files" => {
            use ivaldi_core::mutate::EditFilesArgs; // Import local to block if needed, or global
            let mut args: EditFilesArgs = parse(stripped_name, args)?;
            for edit in &mut args.edits {
                edit.path = ivaldi_core::util::path::expand_tilde(&edit.path);
            }

            if args.edits.is_empty() {
                return respond(
                    ivaldi_core::IvaldiResponse::<Vec<std::path::PathBuf>>::success(vec![]),
                );
            }
            let (root, journal) = project_journal(state)?;

            let response = Mutator::edit_files(&root, args, &journal).await;

            respond(response)
        }
        "toggle_checkbox" => {
            let mut args: ToggleCheckboxArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let (root, journal) = project_journal(state)?;

            let response = Mutator::toggle_checkbox(&root, args, &journal).await;
            respond(response)
        }
        "append_to_section" => {
            let mut args: AppendToSectionArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let (root, journal) = project_journal(state)?;

            let response = Mutator::append_to_section(&root, args, &journal).await;
            respond(response)
        }
        "undo" => {
            let _args: UndoArgs = parse(stripped_name, args)?;
            let (root, journal) = project_journal(state)?;

            let response = Undoer::undo_last(&root, &journal);
            respond(response)
        }
        // Session Tools
        "session_init" => {
            let args: SessionInitArgs = parse(stripped_name, args)?;
            let response = session::session_init(args, state)?;
            respond(response)
        }
        "session_list" => {
            let args: SessionListArgs = parse(stripped_name, args)?;
            let response = session::session_list(args, state)?;
            respond(response)
        }
        "session_get" => {
            let args: SessionGetArgs = parse(stripped_name, args)?;
            let response = session::session_get(args, state)?;
            respond(response)
        }
        "session_update" => {
            let args: SessionUpdateArgs = parse(stripped_name, args)?;
            let response = session::session_update(args, state)?;
            respond(response)
        }

        "rename_symbol" => {
            let mut args: RenameSymbolArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(std::path::PathBuf::from(&args.path))
                .to_string_lossy()
                .to_string();

            let (root, journal) = project_journal(state)?;

            // Plan first: a directory/project rename discovers its files,
            // and every one of them must pass the policy gate before a
            // byte is written. The pre-dispatch gate only saw `path`.
            let plan = match ivaldi_core::mutate::rename_symbol::plan(&root, &args).await {
                Ok(plan) => plan,
                Err(e) => return respond(ivaldi_core::IvaldiResponse::<Value>::from_error(e)),
            };
            if let Some(refusal) =
                crate::protocol::policy_gate(state, "rename_symbol", &plan.targets())
            {
                return respond(refusal);
            }
            let response = ivaldi_core::mutate::rename_symbol::apply(&root, &args, plan, &journal);
            respond(response)
        }

        // Analysis Tools
        "tree" => {
            // Alias: analyze_dir with the AST annotation on by default.
            let mut raw = args;
            if let Some(obj) = raw.as_object_mut() {
                obj.entry("with_ast").or_insert(serde_json::json!(true));
            }
            let mut args: AnalyzeDirArgs = parse(stripped_name, raw)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let response = Analyzer::analyze_dir(args);
            respond(response)
        }
        "slice_codebase" => {
            let mut args: SliceCodebaseArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let response = ivaldi_core::observe::slice_codebase(args).await;
            respond(response)
        }
        "analyze_dir" => {
            let mut args: AnalyzeDirArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            // Heuristic compatibility: apply gitignore default from config if needed
            // (AnalyzeDirArgs has ignore_patterns, but we might want to respect global config too)
            // For now, simple pass-through.

            let response = Analyzer::analyze_dir(args);
            respond(response)
        }
        "analyze_file" => {
            let mut args: AnalyzeFileArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);

            let response = Analyzer::analyze_file(args);
            respond(response)
        }
        "search_code" => {
            let mut args: SearchCodeArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);
            if state.config().enable_gitignore && !args.enable_gitignore {
                args.enable_gitignore = true;
            }

            // Add configurable timeout protection to prevent client timeouts/crashes
            // IVALDI_SEARCH_TIMEOUT: Timeout for code search operations in seconds (default: 30)
            let timeout_secs = std::env::var("IVALDI_SEARCH_TIMEOUT")
                .unwrap_or_else(|_| "30".to_string())
                .parse::<u64>()
                .unwrap_or(30);

            let response = tokio::time::timeout(
                std::time::Duration::from_secs(timeout_secs),
                ivaldi_core::observe::search_code(args)
            ).await
            .map_err(|_| ToolError::Execution(
                format!("Search operation timed out after {} seconds. Try narrowing your search scope or increase IVALDI_SEARCH_TIMEOUT.", timeout_secs)
            ))?;

            respond(response)
        }
        "search_text" => {
            let mut args: SearchTextArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);
            let timeout_secs = std::env::var("IVALDI_SEARCH_TIMEOUT")
                .unwrap_or_else(|_| "30".to_string())
                .parse::<u64>()
                .unwrap_or(30);
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(timeout_secs),
                ivaldi_core::observe::search_text(args),
            )
            .await
            .map_err(|_| {
                ToolError::Execution(format!(
                    "search_text timed out after {} seconds. Narrow `path`/`depth`/`glob` or raise IVALDI_SEARCH_TIMEOUT.",
                    timeout_secs
                ))
            })?;
            respond(response)
        }
        "trace_symbol" => {
            let mut args: TraceSymbolArgs = parse(stripped_name, args)?;
            args.path = ivaldi_core::util::path::expand_tilde(args.path);
            let timeout_secs = std::env::var("IVALDI_SEARCH_TIMEOUT")
                .unwrap_or_else(|_| "30".to_string())
                .parse::<u64>()
                .unwrap_or(30);
            let response = tokio::time::timeout(
                std::time::Duration::from_secs(timeout_secs),
                ivaldi_core::observe::trace_symbol(args),
            )
            .await
            .map_err(|_| {
                ToolError::Execution(format!(
                    "trace_symbol timed out after {} seconds. Narrow `path`/`depth` or raise IVALDI_SEARCH_TIMEOUT.",
                    timeout_secs
                ))
            })?;
            respond(response)
        }
        "git_read" => {
            let args: GitReadArgs = parse(stripped_name, args)?;
            // The repository is the project's. The old code passed the
            // session's working root under the name `project_root`.
            let project_root = state.get_session().project_root;
            respond(ivaldi_core::observe::git::git_read(args, Some(&project_root)).await)
        }
        #[cfg(target_os = "linux")]
        "read_syslogs" => {
            let args: ReadSyslogsArgs = parse(stripped_name, args)?;
            respond(ivaldi_core::observe::syslogs::read_syslogs(args).await)
        }

        _ => Err(ToolError::NotFound(name.into())),
    }
}
