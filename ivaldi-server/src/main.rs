//! # ivaldi-server
//!
//! MCP (Model Context Protocol) server for AI Agent file operations.
//!
//! ## PURPOSE
//!
//! This is the primary interface for AI Agents. While humans may use
//! the CLI (`ivaldi`), agents should connect to this MCP server.
//!
//! ## MCP TOOLS
//!
//! ### Observe
//! - `find_files`, `list_dir`, `tree` - navigate (.agentignore aware)
//! - `read_file`, `read_files` - read whole files or one element/section
//! - `search_code`, `search_text`, `analyze_file`, `analyze_dir`,
//!   `slice_codebase`, `trace_symbol` - structural and literal search
//! - `git_read`, `read_syslogs` - read-only history and logs
//!
//! ### Mutate
//! - `write_file`, `edit_file`, `edit_files`, `rename_symbol`,
//!   `append_to_section`, `toggle_checkbox` - every write is journaled and backed up
//!
//! ### Execute and recover
//! - `run_command` - execute commands under the configured policy
//! - `undo` - revert the last operation(s)
//! - `session_init`, `session_get`, `session_update`, `session_list`
//!
//! The generated list with schemas is `docs/MAN_AGENT.json`.
//!
//! ## THE THIRD CHANNEL
//!
//! Every MCP response uses `IvaldiResponse<T>` which includes:
//! - `status` - success/warning/error
//! - `result` - the operation result
//! - `advisory` - coaching messages (stdinfo)
//! - `error` - structured error details
//!
//! ## ADT INTEGRATION
//!
//! Before each operation, the server may query the ADT:
//! ```text
//! vecdb search "error: {similar_operation}" --collection adt_wisdom
//! ```
//! Matches are injected into the advisory channel as suggestions.
//!
//! ## TRANSPORT
//!
//! - Default: stdio (for integration with editors/agents)
//! - Optional: HTTP (for remote/multi-agent scenarios)
//!
//! ## PHILOSOPHY
//!
//! The server is the "frontal cortex" for agent operations:
//! 1. Receive tool call
//! 2. Query ADT for wisdom (prophetic errors)
//! 3. Run pre-flight validation
//! 4. Execute via ivaldi-core
//! 5. Collect advisories
//! 6. Return structured response

use std::panic;
use tracing::{error, info, warn};
use tracing_subscriber::prelude::*;

mod adt;
mod protocol;
mod response;
mod server_http;
mod state;
mod tools;
mod transport_stdio;

use clap::Parser;
use ivaldi_core::config::GlobalConfig;
use ivaldi_server::{Args, Transport};
use state::ServerState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Parse CLI arguments (includes ENV var fallback)
    let cli_args = Args::parse();

    // Initialize logging with IVALDI_LOG (user-friendly) or RUST_LOG (advanced)
    let log_filter = if let Ok(ivaldi_log) = std::env::var("IVALDI_LOG") {
        // User-friendly IVALDI_LOG levels
        match ivaldi_log.to_lowercase().as_str() {
            "off" => "off".to_string(),
            "error" => "ivaldi_server=error,ivaldi_core=error".to_string(),
            "warn" => "ivaldi_server=warn,ivaldi_core=warn".to_string(),
            "info" => "ivaldi_server=info,ivaldi_core=info".to_string(),
            "debug" => "ivaldi_server=debug,ivaldi_core=info".to_string(),
            "trace" => "ivaldi_server=trace,ivaldi_core=debug".to_string(),
            _ => {
                eprintln!(
                    "Warning: Invalid IVALDI_LOG value '{}'. Valid values: off, error, warn, info, debug, trace. Defaulting to 'info'.",
                    ivaldi_log
                );
                "ivaldi_server=info,ivaldi_core=info".to_string()
            }
        }
    } else if let Ok(rust_log) = std::env::var("RUST_LOG") {
        // Fall back to RUST_LOG for advanced users
        rust_log
    } else {
        // Default to info level
        "ivaldi_server=info,ivaldi_core=info".to_string()
    };

    // Initialize tracing subscriber - journald is Linux-only
    #[cfg(target_os = "linux")]
    {
        use std::io::IsTerminal;
        let journald_layer = tracing_journald::layer().ok();
        let fmt_layer = tracing_subscriber::fmt::layer()
            .with_ansi(std::io::stderr().is_terminal())
            .with_writer(std::io::stderr);
        tracing_subscriber::registry()
            .with(journald_layer)
            .with(fmt_layer)
            .with(tracing_subscriber::EnvFilter::new(log_filter))
            .init();
    }

    #[cfg(not(target_os = "linux"))]
    {
        use std::io::IsTerminal;
        let fmt_layer = tracing_subscriber::fmt::layer()
            .with_ansi(std::io::stderr().is_terminal())
            .with_writer(std::io::stderr);
        tracing_subscriber::registry()
            .with(fmt_layer)
            .with(tracing_subscriber::EnvFilter::new(log_filter))
            .init();
    }

    // Global panic hook: log panic info before process terminates
    // This ensures Agent gets useful info even on catastrophic failure
    panic::set_hook(Box::new(|panic_info| {
        let payload = panic_info.payload();
        let msg = if let Some(s) = payload.downcast_ref::<&str>() {
            s.to_string()
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            "Unknown panic payload".to_string()
        };

        let location = panic_info
            .location()
            .map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()))
            .unwrap_or_else(|| "unknown location".to_string());

        // Log to journald/stderr so it's captured
        eprintln!("PANIC at {}: {}", location, msg);
        // Also try tracing (may not work if runtime is dead)
        tracing::error!(location = %location, message = %msg, "CRITICAL: Server panic");
    }));

    // Build identity (crate version, plus `+<sha>[-dirty]` off a clean tag),
    // computed once by build.rs — the same string serverInfo reports.
    let server_version = env!("IVALDI_SERVER_VERSION");

    info!(version = server_version, "ivaldi-server starting");

    // 0. Load Configuration
    // Try CLI path -> ENV -> Default
    let config_path = cli_args.config.as_deref().map(std::path::PathBuf::from);
    let mut config = GlobalConfig::load(config_path.as_deref()).unwrap_or_else(|e| {
        warn!(error = %e, "Failed to load config file. using defaults.");
        GlobalConfig::default()
    });

    // 1. Apply CLI Overrides (like exec_sandboxing)
    if cli_args.enable_gitignore {
        config.enable_gitignore = true;
    }
    if let Some(features) = &cli_args.exec_sandboxing {
        use ivaldi_core::execution::IsolationMode;
        use ivaldi_server::cli::SandboxFeature;

        // If specific features are requested, we enable Bubblewrap mode
        if features.iter().any(|f| {
            matches!(
                f,
                SandboxFeature::Fs | SandboxFeature::Net | SandboxFeature::All
            )
        }) {
            config.safety.isolation_mode = IsolationMode::Bubblewrap;
        }

        for feature in features {
            match feature {
                SandboxFeature::Fs => config.safety.ro_bind_root = true,
                SandboxFeature::Net => config.safety.network_isolation = true,
                SandboxFeature::All => {
                    config.safety.isolation_mode = IsolationMode::Bubblewrap;
                    config.safety.ro_bind_root = true;
                    config.safety.network_isolation = true;
                }
            }
        }
    }

    info!(
        "Status: Operational (v{}) - OpenCode Compatible",
        server_version
    );
    if let ivaldi_core::execution::IsolationMode::Bubblewrap = config.safety.isolation_mode {
        info!(
            fs_isolation = config.safety.ro_bind_root,
            network_isolation = config.safety.network_isolation,
            "Safety: Sandbox ENABLED"
        );
    }

    // 2. Initialize State with Config
    let state = match ServerState::new(
        config,
        cli_args.tool_namespace.clone(),
        cli_args.response_mode.clone(),
    ) {
        Ok(s) => s,
        Err(e) => {
            // Fatal, so it goes to stderr unconditionally (the panic-hook
            // pattern above): `IVALDI_LOG=off` must not be able to silence a
            // refused start. The FULL chain, not just the top layer — for a
            // policy load failure the chain names the policy directory and
            // the offending .cedar file (`{:#}` joins context and causes
            // with ": "; `%e` would show only the top context).
            let chain = format!("{:#}", e);
            eprintln!("CRITICAL: Failed to initialize server state: {}", chain);
            error!(error = %chain, "CRITICAL: Failed to initialize server state");
            std::process::exit(1);
        }
    };

    // Log the actual mode being used
    info!(
        "🚀 Server initialized with response mode: {:?}",
        state.response_mode()
    );
    info!("📝 Tool namespace: {:?}", state.tool_namespace());
    info!("🔧 Transport: {:?}", cli_args.transport);

    // Log environment variables for debugging (especially for OpenCode integration)
    info!("🌍 === Environment Variables Check ===");
    if let Ok(mode) = std::env::var("IVALDI_RESPONSE_MODE") {
        info!("🌍 ENV IVALDI_RESPONSE_MODE: {}", mode);
    } else {
        info!("🌍 ENV IVALDI_RESPONSE_MODE: not set (defaulting to AUTO mode)");
    }

    // Log all IVALDI_* environment variables for debugging
    for (key, value) in std::env::vars() {
        if key.starts_with("IVALDI_") {
            info!("🌍 ENV {}: {}", key, value);
        }
    }

    // Check for OpenCode-specific indicators
    if std::env::var("OPENAI_API_KEY").is_ok() {
        info!("🌍 Detected OPENAI_API_KEY - possible OpenCode client");
    }

    if let Ok(parent) = std::env::var("PARENT_PROCESS") {
        info!("🌍 Parent process: {}", parent);
    }

    info!("🌍 === End Environment Variables ===");

    if state.config().enable_gitignore {
        info!("Config: Gitignore Filtering ENABLED");
    }

    if let Some(config) = &cli_args.config {
        info!(path = config, "Config: custom file loaded");
    }

    // Initialize Middleware (ADT support enabled via IVALDI_ADT_ENABLED)
    let adt_client = if std::env::var("IVALDI_ADT_ENABLED").is_ok() {
        let url = std::env::var("IVALDI_VECDB_URL").ok();
        info!(
            "ADT: Wisdom Layer ENABLED (Target: {})",
            url.as_deref().unwrap_or("http://localhost:8080")
        );
        Some(adt::AdtClient::new(url))
    } else {
        None
    };

    let middleware = std::sync::Arc::new(tools::middleware::Middleware::new(adt_client));

    // 2. Transport Loop
    match cli_args.transport {
        Transport::Stdio => {
            transport_stdio::run(state, cli_args.clone(), middleware).await?;
        }
        Transport::Http => {
            info!(port = cli_args.port, "Mode: MCP JSON-RPC via HTTP");
            server_http::run(cli_args.port, state, middleware, cli_args.clone()).await?;
        }
    }

    Ok(())
}
