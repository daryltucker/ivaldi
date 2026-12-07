//! CLI argument definitions for ivaldi-server
//!
//! This module defines the command-line interface for the server.
//! The Args struct is used both at runtime (for parsing) and at build-time
//! (for auto-generating documentation via clap's CommandFactory).

use clap::{Parser, ValueEnum};
use ivaldi_core::session::ConversationMode;

#[derive(Debug, Clone, ValueEnum)]
pub enum ResponseMode {
    /// MCP Standard: errors in `error` field
    Mcp,
    /// OpenAI chat completions API format (for OpenAI-compatible clients)
    #[clap(name = "openai")]
    Openai,
    /// Auto-detect based on client capabilities (default)
    Auto,
}

#[derive(Debug, Clone, ValueEnum)]
pub enum Transport {
    Stdio,
    Http,
}

#[derive(Debug, Clone, ValueEnum, PartialEq, Eq)]
pub enum SandboxFeature {
    /// Filesystem isolation (Read-only root, bind-mounted project)
    Fs,
    /// Network isolation (No internet access)
    Net,
    /// Enable all isolation features
    All,
}

/// ivaldi-server: MCP server for AI Agent file operations
#[derive(Parser, Debug, Clone)]
#[command(name = "ivaldi-server")]
#[command(about = "MCP server for AI Agent file operations", long_about = None)]
pub struct Args {
    /// Conversation ID for naked/stdio drivers (overrides IDE metadata)
    #[arg(long, env = "IVALDI_CONVERSATION_ID")]
    pub conversation_id: Option<String>,

    /// Conversation mode: persist (default, full tracking) or incognito (ephemeral, no vecdb)
    #[arg(long, env = "IVALDI_CONVERSATION_MODE", value_parser = parse_conversation_mode)]
    pub conversation_mode: Option<ConversationMode>,

    /// Tool namespace prefix (helps avoid clashes with other MCP servers)
    #[arg(long, env = "IVALDI_TOOL_NAMESPACE")]
    pub tool_namespace: Option<String>,

    /// Path to a custom configuration file
    #[arg(long, short = 'c', env = "IVALDI_CONFIG")]
    pub config: Option<String>,

    /// Honour .gitignore in find_files, list_dir and search_code (off by default: they skip only .agentignore)
    #[arg(long, env = "IVALDI_ENABLE_GITIGNORE")]
    pub enable_gitignore: bool,

    /// Sandbox run_command with bubblewrap, comma-separated: fs, net or all (e.g. fs,net)
    #[arg(long, value_delimiter = ',', env = "IVALDI_EXEC_SANDBOXING")]
    pub exec_sandboxing: Option<Vec<SandboxFeature>>,

    /// Transport mode: stdio (default) or http
    #[arg(long, value_enum, default_value_t = Transport::Stdio, env = "IVALDI_TRANSPORT")]
    pub transport: Transport,

    /// Response format mode: mcp, openai, or auto (default: auto)
    #[arg(long, value_enum, default_value_t = ResponseMode::Auto, env = "IVALDI_RESPONSE_MODE")]
    pub response_mode: ResponseMode,

    /// Port for HTTP server (default: 8080)
    #[arg(long, default_value_t = 8080, env = "IVALDI_PORT")]
    pub port: u16,
}

fn parse_conversation_mode(s: &str) -> Result<ConversationMode, String> {
    s.parse()
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_args_defaults() {
        let args = Args::parse_from(["ivaldi-server"]);
        assert!(matches!(args.transport, Transport::Stdio));
        assert!(matches!(args.response_mode, ResponseMode::Auto));
        assert_eq!(args.port, 8080);
        assert!(args.tool_namespace.is_none());
    }

    #[test]
    fn test_args_overrides() {
        let args = Args::parse_from([
            "ivaldi-server",
            "--transport",
            "http",
            "--port",
            "9099",
            "--response-mode",
            "mcp",
            "--tool-namespace",
            "ivaldi",
            "--exec-sandboxing=fs,net",
        ]);
        assert!(matches!(args.transport, Transport::Http));
        assert_eq!(args.port, 9099);
        assert!(matches!(args.response_mode, ResponseMode::Mcp));
        assert_eq!(args.tool_namespace.as_deref(), Some("ivaldi"));
        let features = args.exec_sandboxing.expect("features parsed");
        assert_eq!(features.len(), 2);
    }
}
