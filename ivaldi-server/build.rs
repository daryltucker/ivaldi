use schemars::schema_for;
use serde_json::json;
use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;
use vecq::{FileType, convert_to_json, parse_file, query_json};

use ivaldi_core::list::ListDirArgs;
use ivaldi_core::mutate::{
    AppendToSectionArgs, EditFileArgs, EditFilesArgs, RenameSymbolArgs, ToggleCheckboxArgs,
    WriteFileArgs,
};
use ivaldi_core::navigate::FindFilesArgs;
use ivaldi_core::observe::{
    AnalyzeDirArgs, AnalyzeFileArgs, GitReadArgs, ReadFileArgs, ReadFilesArgs, ReadSyslogsArgs,
    SearchCodeArgs, SearchTextArgs, SliceCodebaseArgs, TraceSymbolArgs,
};
use ivaldi_core::session::types::{
    SessionGetArgs, SessionInitArgs, SessionListArgs, SessionUpdateArgs,
};
use ivaldi_core::undo::UndoArgs;

include!("build_annotations.rs");
include!("build_docs.rs");

/// Run git in the crate's own source tree; `None` when git or the repository
/// is absent (a crates.io or Docker build) or the command fails.
fn git(manifest_dir: &str, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(manifest_dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The version every surface reports (`serverInfo.version`, startup logs):
/// the crate version alone for a clean build of a tagged commit, else
/// SemVer build metadata `+<sha>[-dirty]`, so a stale or locally modified
/// server is distinguishable from the release over the wire.
///
/// Everything is decided here, at build time, in ivaldi's own source tree.
/// Asking git at runtime would ask the user's project (the server's cwd).
fn server_version(manifest_dir: &str) -> String {
    let crate_version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let Some(sha) = git(manifest_dir, &["rev-parse", "--short=7", "HEAD"]) else {
        return crate_version; // no repository: nothing more to say honestly
    };
    let dirty = git(manifest_dir, &["status", "--porcelain"])
        .map(|s| !s.is_empty())
        .unwrap_or(true);
    let tagged = git(
        manifest_dir,
        &["describe", "--exact-match", "--tags", "HEAD"],
    )
    .is_some();
    match (tagged, dirty) {
        (true, false) => crate_version,
        (_, true) => format!("{crate_version}+{sha}-dirty"),
        (false, false) => format!("{crate_version}+{sha}"),
    }
}

/// Re-run this script whenever the identity can change. Without these the
/// version froze at whatever the last `build.rs` edit saw: commit, and the
/// binary still claimed the previous sha. Watched: HEAD and the ref it points
/// at (commits, checkouts), packed refs and tags (release-ness), the index
/// (staging), and the server sources (edits that change this binary;
/// ivaldi-core edits already re-run the script as a build-dependency).
fn watch_identity_inputs(manifest_dir: &str) {
    let Some(git_dir) = git(manifest_dir, &["rev-parse", "--absolute-git-dir"]) else {
        return;
    };
    let git_dir = Path::new(&git_dir);
    for f in ["HEAD", "index", "packed-refs", "refs/tags"] {
        println!("cargo:rerun-if-changed={}", git_dir.join(f).display());
    }
    if let Some(head_ref) = git(manifest_dir, &["symbolic-ref", "-q", "HEAD"]) {
        println!(
            "cargo:rerun-if-changed={}",
            git_dir.join(head_ref).display()
        );
    }
    println!("cargo:rerun-if-changed=src");
}

fn main() -> anyhow::Result<()> {
    // 1. Setup paths
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR")?;

    // 2. Build identity, read via env!("IVALDI_SERVER_VERSION")
    println!(
        "cargo:rustc-env=IVALDI_SERVER_VERSION={}",
        server_version(&manifest_dir)
    );
    watch_identity_inputs(&manifest_dir);

    // 3. Generate Schemas
    let schemas = vec![
        ("find_files", schema_for!(FindFilesArgs)),
        ("read_file", schema_for!(ReadFileArgs)),
        ("read_files", schema_for!(ReadFilesArgs)),
        ("list_dir", schema_for!(ListDirArgs)),
        ("run_command", schema_for!(RunCommandArgs)),
        ("write_file", schema_for!(WriteFileArgs)),
        ("edit_file", schema_for!(EditFileArgs)),
        ("edit_files", schema_for!(EditFilesArgs)),
        ("rename_symbol", schema_for!(RenameSymbolArgs)),
        ("toggle_checkbox", schema_for!(ToggleCheckboxArgs)),
        ("append_to_section", schema_for!(AppendToSectionArgs)),
        ("undo", schema_for!(UndoArgs)),
        ("analyze_dir", schema_for!(AnalyzeDirArgs)),
        ("analyze_file", schema_for!(AnalyzeFileArgs)),
        ("tree", schema_for!(AnalyzeDirArgs)),
        ("slice_codebase", schema_for!(SliceCodebaseArgs)),
        ("search_code", schema_for!(SearchCodeArgs)),
        ("search_text", schema_for!(SearchTextArgs)),
        ("trace_symbol", schema_for!(TraceSymbolArgs)),
        ("git_read", schema_for!(GitReadArgs)),
        ("read_syslogs", schema_for!(ReadSyslogsArgs)),
        // Session Management
        ("session_init", schema_for!(SessionInitArgs)),
        ("session_list", schema_for!(SessionListArgs)),
        ("session_get", schema_for!(SessionGetArgs)),
        ("session_update", schema_for!(SessionUpdateArgs)),
    ];

    let config_schema = schema_for!(ivaldi_core::config::GlobalConfig);

    // 3. Combine into Tool Objects
    let mut tools_json = Vec::new();
    for (name, schema) in schemas {
        // Extract description from schema (doc comments)
        let description = if name == "tree" {
            // Alias tool: shares AnalyzeDirArgs but its own contract.
            "Annotated directory tree: analyze_dir with `with_ast` on by default. \
             Each file carries an AST summary (functions/structs/imports/todos/complexity) \
             from vecq, or `ast: null` with a reason for unsupported types. \
             The meaningful replacement for `tree -L`."
                .to_string()
        } else {
            schema
                .schema
                .metadata
                .as_ref()
                .and_then(|m| m.description.as_ref())
                .cloned()
                .unwrap_or_else(|| format!("No description found for {}", name))
        };

        let mut tool = json!({
            "name": name,
            "description": description,
            "annotations": tool_annotations(name),
            "inputSchema": schema
        });

        // Normalize schema for universal compatibility (removes extended JSON Schema fields)
        normalize_schema(&mut tool["inputSchema"]);
        tools_json.push(tool);
    }

    // 4. Construct Final JSON (Agent Runtime)
    let manual_json = json!({
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": "mcp-2024-11-05",
        "generated_at": "build-time",
        "tools": tools_json,
    });

    // 5. Generate CONFIGURATION.md
    let config_docs = generate_config_docs(&config_schema)?;
    let config_path = Path::new(&manifest_dir).join("../docs/CONFIGURATION.md");

    // Ensure parent directory exists (critical for Docker builds where ../docs might not be copied)
    if let Some(parent) = config_path.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }

    fs::write(&config_path, config_docs)?;

    // 6. Generate MAN_AGENT.json in docs/
    let man_agent_path = Path::new(&manifest_dir).join("../docs/MAN_AGENT.json");

    // Ensure parent directory exists (though likely handled by previous block)
    if let Some(parent) = man_agent_path.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }

    fs::write(&man_agent_path, serde_json::to_string_pretty(&manual_json)?)?;

    // 7. Write runtime manual (OUT_DIR and project root for embedding)
    let out_dir = std::env::var("OUT_DIR")?;
    let dest_path = Path::new(&out_dir).join("runtime_manual.json");
    fs::write(&dest_path, serde_json::to_string_pretty(&manual_json)?)?;
    let _ = fs::write(
        Path::new(&manifest_dir).join("runtime_manual.json"),
        serde_json::to_string_pretty(&manual_json)?,
    );

    // 8. Generate IDE Metadata Schema (ivaldi.schema.json)
    let meta_schema = schema_for!(ivaldi_core::meta::ToolCallContext);
    let meta_schema_path = Path::new(&manifest_dir).join("../docs/ivaldi.schema.json");

    // Ensure parent directory exists
    if let Some(parent) = meta_schema_path.parent()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }

    fs::write(
        &meta_schema_path,
        serde_json::to_string_pretty(&meta_schema)?,
    )?;

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=build_schemas.rs");
    println!("cargo:rerun-if-changed=build_annotations.rs");
    println!("cargo:rerun-if-changed=build_docs.rs");
    Ok(())
}

fn generate_config_docs(schema: &schemars::schema::RootSchema) -> anyhow::Result<String> {
    let mut docs = String::from("# Configuration\n\n");
    docs.push_str("`ivaldi-server` is configured by flags, by the environment variable beside each flag, and optionally by a configuration file. A flag or variable overrides the file. This page is generated from the server's source on every build.\n\n");

    // Server-specific CLI options (auto-generated from vecq parsing of src/cli.rs)
    docs.push_str("## Server flags\n\n");
    docs.push_str("| Option | Environment Variable | CLI Flag | Description | Default |\n");
    docs.push_str("|--------|----------------------|----------|-------------|---------|\n");

    // Use vecq library with custom jq filter to extract Args struct metadata at compile-time
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let cli_path = Path::new(&manifest_dir).join("src/cli.rs");

    // Read source and filter files
    let cli_content = fs::read_to_string(&cli_path).unwrap_or_default();

    // NOTE: This filter is a copy of `ivaldi-server/functions/extract_cli_args.jq`.
    // If we ever change that file, we must update this fixture.
    // We embed it here to avoid build-time file dependency issues in Docker.
    const CLI_ARGS_FILTER: &str = r###"
.structs[]
| select(.name == "Args")
| .content
| split("\n")
| . as $lines
| reduce range(0; length) as $i (
    [];
    if $lines[$i] | test("^\\s*///") then
      # Found a doc comment
      . + [{
        description: ($lines[$i] | gsub("^\\s*///\\s*"; "")),
        line: $i
      }]
    else
      .
    end
  )
| map(
    . as $doc
    | $lines[$doc.line + 1] as $attr_line
    | $lines[$doc.line + 2] as $field_line
    | if ($attr_line | test("#\\[arg\\(")) then
        {
          description: $doc.description,
          name: ($field_line | gsub("^\\s*pub\\s+"; "") | gsub(":.*$"; "") | gsub("\\s+"; "")),
          env: (
            if ($attr_line | test("env\\s*=\\s*\"")) then
              $attr_line | gsub(".*env\\s*=\\s*\""; "") | gsub("\".*"; "")
            else
              ""
            end
          ),
          flag: (
            if ($attr_line | test("long")) then
              "--" + ($field_line | gsub("^\\s*pub\\s+"; "") | gsub(":.*$"; "") | gsub("\\s+"; ""))
            else
              ""
            end
          ),
          default: (
            if ($attr_line | test("default_value_t\\s*=")) then
              $attr_line | gsub(".*default_value_t\\s*=\\s*"; "") | gsub("[,)].*$"; "")
                | gsub("^.*::"; "") | ascii_downcase
            elif ($field_line | test(":\\s*bool")) then "false"
            else "unset"
            end
          )
        }
      else
        empty
      end
  )
"###;

    if !cli_content.is_empty() {
        // Create a local tokio runtime to run async vecq operations
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        let vecq_result = rt.block_on(async {
            let parsed = parse_file(&cli_content, FileType::Rust).await?;
            let json = convert_to_json(parsed)?;
            query_json(&json, CLI_ARGS_FILTER)
        });

        match vecq_result {
            Ok(results) => {
                // The filter emits one array of rows; accept a bare stream of rows too.
                let items = if !results.is_empty() && results[0].is_array() {
                    results[0].as_array().unwrap().clone()
                } else {
                    results
                };

                for arg in items {
                    let name = arg.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let env = arg.get("env").and_then(|v| v.as_str()).unwrap_or("");
                    let flag = arg
                        .get("flag")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .replace("_", "-");
                    let description = arg
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    let default = arg
                        .get("default")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unset");

                    if !name.is_empty() {
                        docs.push_str(&format!(
                            "| `{}` | `{}` | `{}` | {} | `{}` |\n",
                            name, env, flag, description, default
                        ));
                    }
                }
            }
            Err(e) => {
                eprintln!("Warning: vecq library call failed: {}", e);
                // Fallback
                docs.push_str("| `conversation_id` | `IVALDI_CONVERSATION_ID` | `--conversation-id` | Conversation ID for naked/stdio drivers | None |\n");
                docs.push_str("| `conversation_mode` | `IVALDI_CONVERSATION_MODE` | `--conversation-mode` | Conversation mode | None |\n");
            }
        }
    } else {
        eprintln!("Warning: Could not read cli.rs");
    }

    docs.push('\n');

    // Variables read outside the clap Args, so the table above never sees
    // them. This file IS docs/CONFIGURATION.md (regenerated on every build —
    // a hand edit to the output is lost), so they are written here.
    docs.push_str(RUNTIME_ENV_DOCS);

    // The configuration file's keys, from the GlobalConfig schema.
    docs.push_str(CONFIG_FILE_INTRO);
    docs.push_str("| Key | Description |\n");
    docs.push_str("|-----|-------------|\n");
    if let Some(obj) = &schema.schema.object {
        for (name, subschema) in &obj.properties {
            let metadata = subschema.clone().into_object().metadata;
            let description = metadata
                .as_ref()
                .and_then(|m| m.description.as_ref())
                .map(|s| s.as_str())
                .unwrap_or("");
            docs.push_str(&format!("| `{}` | {} |\n", name, description));
        }
    }
    docs.push_str(CONFIG_FILE_EXAMPLE);

    docs.push_str(STATE_DIR_DOCS);

    Ok(docs)
}

// Include the schema normalization logic
include!("build_schemas.rs");
