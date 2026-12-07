// Tool annotations and the one schema that cannot live in ivaldi-core
// (run_command is a server tool). `include!`d by build.rs.

// Define run_command schema manually since it's in ivaldi_server (circular dependency)
/// Arguments for the run_command tool
///
/// **Behavior**: Executes shell commands with timeout protection and policy controls.
/// **Safety**: Subject to security policy checks. Commands are executed in isolated processes.
/// **Advisory**: Use with caution. Commands may have side effects on the filesystem.
/// **Usage**: Run shell commands like 'git status', 'npm install', or custom scripts.
#[derive(schemars::JsonSchema)]
#[allow(dead_code)]
struct RunCommandArgs {
    /// The program to execute (e.g. "git", "ls")
    command: String,
    /// Arguments to pass to the program
    args: Vec<String>,
    /// One-line, human-readable summary of what this invocation does and
    /// why (e.g. "List failing tests in ivaldi-core"). Required and
    /// non-blank: it is what the operator sees for this call in their
    /// UI/logs, and the journal records it with the command.
    description: String,
    /// Working directory (optional, defaults to project root)
    cwd: Option<String>,
    /// Timeout in milliseconds (default 30000)
    timeout_ms: Option<u64>,
}

/// MCP tool annotations (2025-03-26 spec): display title + behaviour hints.
/// Clients that honor them render a human title on the collapsed tool-call
/// line and can badge read-only vs destructive calls (queue Q-12).
fn tool_annotations(name: &str) -> serde_json::Value {
    let (title, read_only, destructive) = match name {
        "find_files" => ("Find files", true, false),
        "read_file" => ("Read file", true, false),
        "read_files" => ("Read files", true, false),
        "list_dir" => ("List directory", true, false),
        "run_command" => ("Run command", false, true),
        "write_file" => ("Write file", false, true),
        "edit_file" => ("Edit file", false, true),
        "edit_files" => ("Edit files (transactional)", false, true),
        "rename_symbol" => ("Rename symbol", false, true),
        "toggle_checkbox" => ("Toggle checkbox", false, true),
        "append_to_section" => ("Append to section", false, true),
        "undo" => ("Undo last operation", false, true),
        "analyze_dir" => ("Analyze directory", true, false),
        "analyze_file" => ("Analyze file", true, false),
        "tree" => ("Annotated tree", true, false),
        "slice_codebase" => ("Slice codebase (lenses)", true, false),
        "search_code" => ("Search code (AST)", true, false),
        "search_text" => ("Search text (grep, .agentignore-aware)", true, false),
        "trace_symbol" => ("Trace symbol across files", true, false),
        "git_read" => ("Git read", true, false),
        "read_syslogs" => ("Read system logs", true, false),
        "session_init" => ("Session: init", false, false),
        "session_list" => ("Session: list", true, false),
        "session_get" => ("Session: get", true, false),
        "session_update" => ("Session: update", false, false),
        other => (other, false, false),
    };
    json!({
        "title": title,
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
    })
}

