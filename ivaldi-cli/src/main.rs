//! # ivaldi CLI
//!
//! Human-facing command-line interface for ivaldi operations.
//!
//! ## PURPOSE
//!
//! This binary provides a CLI for humans to interact with ivaldi.
//! Agents should use the MCP server (`ivaldi-server`) instead.
//!
//! ## COMMANDS
//!
//! ```text
//! ivaldi find <pattern>      # Find files matching pattern (.agentignore aware)
//! ivaldi read <file>         # Read a file, or one element/section of it
//! ivaldi list <dir>          # List directory contents
//! ivaldi write <file>        # Write/create a file (with pre-flight checks)
//! ivaldi edit <file>         # Edit by element, symbol, section, or anchor
//! ivaldi undo                # Undo the last operation
//! ivaldi status              # Version and configuration
//! ```
//!
//! Full reference: `docs/MAN_HUMAN.md`.
//!
//! ## OUTPUT MODES
//!
//! - Default: Human-readable with colors (when TTY)
//! - `--json`: Machine-readable JSON (IvaldiResponse format)
//!
//! ## ADVISORY DISPLAY
//!
//! When operations include advisory messages, they are displayed:
//! - Info: dim text after result
//! - Warn: yellow prefixed with ⚠
//! - Suggest: blue prefixed with 💡
//!
//! ## PHILOSOPHY
//!
//! The CLI is a thin translation layer:
//! 1. Parse arguments with clap
//! 2. Call ivaldi-core operations
//! 3. Format output for humans
//!
//! All logic lives in ivaldi-core. Never bypass.

mod output;
use output::{
    print_find_results, print_list_results, print_read_result, print_response, print_undo_result,
    print_write_result,
};

use clap::Parser;
use ivaldi_core::list::{FsLister, ListDirArgs, Lister};
use ivaldi_core::mutate::{EditFileArgs, Mutator, WriteFileArgs};
use ivaldi_core::navigate::{FindFilesArgs, FsNavigator, Navigator};
use ivaldi_core::observe::{FsObserver, Observer, ReadFileArgs};
use ivaldi_core::undo::{Journal, Undoer};
use std::io::{self, Read};

mod args;
use args::{Cli, Commands};

fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt::init();
    let cli = Cli::parse();

    // The project is where you ran it: the journal lives in
    // ./.ivaldi/, with no upward search for markers.
    let root = std::env::current_dir()?;

    match cli.command {
        Some(Commands::Find {
            dir,
            pattern,
            depth,
            no_ignore,
        }) => {
            let args = FindFilesArgs {
                path: dir,
                pattern,
                max_depth: depth.unwrap_or(5),
                max_entries: 100,
                timeout_ms: 5000,
                enable_gitignore: !no_ignore,
                respect_agentignore: true,
            };
            let response = FsNavigator::find_files(args);
            print_find_results(&response, cli.json);
        }
        Some(Commands::Read {
            path,
            from,
            to,
            force,
            query,
            section,
            grep,
            context,
            limit,
        }) => {
            let args = ReadFileArgs {
                path,
                from_line: from,
                to_line: to,
                force,
                query,
                section: (!section.is_empty()).then_some(section),
                grep,
                context_lines: context,
                limit: limit.unwrap_or(0),
            };
            let response = FsObserver::read_file(args);
            print_read_result(&response, cli.json);
        }
        Some(Commands::List { path, all }) => {
            let args = ListDirArgs {
                path,
                sort: true,
                show_hidden: all,
                enable_gitignore: false,
                respect_agentignore: true,
            };
            let response = FsLister::list_dir(args);
            print_list_results(&response, cli.json);
        }
        Some(Commands::Write {
            path,
            content,
            force,
            append,
        }) => {
            // 1. Resolve content (Arg or Stdin)
            let text_content = match content {
                Some(s) => s,
                None => {
                    let mut buffer = String::new();
                    io::stdin().read_to_string(&mut buffer)?;
                    buffer
                }
            };

            // 2. Initialize Journal from Root
            let journal_path = root.join(".ivaldi/journal.jsonl");
            let journal = match Journal::for_project(&root) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("Failed to open journal at {:?}: {}", journal_path, e);
                    return Ok(());
                }
            };

            // 3. Execute
            let args = WriteFileArgs {
                path,
                content: text_content,
                overwrite: force,
                append,
            };

            // Pass root to Mutator
            let response = Mutator::write_file(&root, args, &journal);
            print_write_result(&response, cli.json);
        }
        Some(Commands::Edit {
            path,
            query,
            section,
            anchor,
            grep,
            from,
            to,
            replacement,
        }) => {
            let journal_path = root.join(".ivaldi/journal.jsonl");
            let journal = match Journal::for_project(&root) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("Failed to open journal at {:?}: {}", journal_path, e);
                    return Ok(());
                }
            };

            let args = EditFileArgs {
                path,
                replacement,
                query,
                section: (!section.is_empty()).then_some(section),
                anchor,
                grep,
                from_line: from,
                to_line: to,
                preview: false,
            };

            // Edit is async
            let rt = tokio::runtime::Runtime::new()?;
            let response = rt.block_on(async { Mutator::edit_file(&root, args, &journal).await });

            // Use generic print for the new return type
            print_response(&response, cli.json);
        }
        Some(Commands::Undo) => {
            let journal_path = root.join(".ivaldi/journal.jsonl");
            let journal = match Journal::for_project(&root) {
                Ok(j) => j,
                Err(e) => {
                    eprintln!("Failed to open journal at {:?}: {}", journal_path, e);
                    return Ok(());
                }
            };

            let response = Undoer::undo_last(&root, &journal);
            print_undo_result(&response, cli.json);
        }
        Some(Commands::Status) => {
            println!("ivaldi v{}", env!("CARGO_PKG_VERSION"));
            println!("Status: Operational (v{})", env!("CARGO_PKG_VERSION"));
            println!("Modules: Navigation, Observation, Sensors, Mutation (Undo)");
            println!("Project Root: {:?}", root);
            if let Some(config) = &cli.config {
                println!("Config File: {}", config);
            }
        }
        None => {
            use clap::CommandFactory;
            Cli::command().print_help()?;
        }
    }

    Ok(())
}
