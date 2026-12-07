# ivaldi-mcp 🔍🛡️

**Professional, Safety-First File Operations for AI Agents.**

`ivaldi-mcp` is a Model Context Protocol (MCP) server for autonomous agents that read and change files. Agents address *things* — a function, a list item under a heading, a symbol — never line positions, and every change is journaled so it can be undone.

## 🚀 Key Features

- **🎯 Semantic addressing**: `edit_file --query` replaces an element's exact bytes (a function, a JSON pair, a Markdown list item) and nothing around it. Markdown is addressed by heading path (`section: ["Title", "Tasks"]`).
- **🚥 Structured errors**: every refusal carries a machine-readable code (`invalid_arg`, `outside_root`, `query_error`, …) and, for edits, the real source lines around the best candidate — the retry needs no re-read.
- **📜 Event journal and undo**: every file write and every command is one journal event (tool, parameters, target, checksums). Files git does not ignore are backed up first, so `undo` can restore them; ignored files (`.env`, build output) are journaled with hashed parameters and never copied.
- **🛡️ A hard boundary**: every path — relative or absolute — must stay inside the directory the client opened Ivaldi in (or `IVALDI_ROOT`). Optional [Cedar](https://www.cedarpolicy.com/) `forbid` rules refuse specific writes or commands, and fail closed.

## 🆕 New in v1.1.0

- `query` edits are byte-exact: read an element with `read_file --query`, write it back the same way.
- Markdown sections as addresses on `read_file`, `edit_file`, `search_code`, `toggle_checkbox` and `append_to_section`.
- `search_text` (grep over a tree, without build output and vendored code) and `trace_symbol` (definition, call sites, callers, callees).
- `anchor`: replace literal text that must occur exactly once.
- `edit_files` resolves every edit against the original file, then applies them all or none.
- Cedar `forbid` rules are enforced, and a policy set that will not load stops the server instead of being ignored.
- `edit_json` is gone: `edit_file --query` with `.pairs[]`/`.objects[]` edits JSON surgically.

The full list, including every changed argument, is in [`CHANGELOG.md`](CHANGELOG.md).

## 🛠️ Tool Suite

| Area | Tool | Description |
| :--- | :--- | :--- |
| **Radar** | `find_files` | Glob pattern search (respects .agentignore; .gitignore opt-in). |
| **Map** | `list_dir` | High-fidelity local directory awareness. |
| **Map** | `tree` | Annotated tree (`analyze_dir` + AST summaries; replacement for `tree -L`). |
| **Map** | `slice_codebase` | One-walk multi-lens projection: tree/structural/dependency/docs/shape/churn. |
| **Microscope** | `analyze_dir` | Recursive directory structure summary (respects .agentignore). |
| **X-Ray** | `analyze_file` | Deep single-file analysis: symbols, imports, TODOs. |
| **X-Ray** | `search_code` | AST-aware structural code search (jq-style queries; Markdown `section` scoping). |
| **X-Ray** | `search_text` | Regex over files, grouped by file with context; `.agentignore`-aware (bypassable), binaries skipped — grep without the noise. |
| **X-Ray** | `trace_symbol` | Follow a symbol across files: definition, call sites by file, callers, callees — no grep. |
| **Telescope** | `read_file` | Focused file reading with blast shields (size limits, binary protection). |
| **Telescope** | `read_files` | Batch-read multiple files at once. |
| **Scalpel** | `edit_file` | Byte-exact element edits (`query` + Markdown `section`), `anchor`, `grep`, `from_line`-`to_line` — exactly one selector. |
| **Scalpel** | `edit_files` | Transactional multi-file edit (resolve-then-apply; atomic per batch). |
| **Scalpel** | `rename_symbol` | AST-aware rename (file/directory/project scope). |
| **Scalpel** | `toggle_checkbox` | Toggle Markdown checkboxes by content match, scoped by heading path. |
| **Scalpel** | `append_to_section` | Semantic append to a section by heading path (Markdown) or name (Rust/Go). |
| **Hammer** | `write_file` | Atomic file creation; an existing file needs `overwrite` or `append`. |
| **CLI** | `run_command` | Shell exec with policy gate + required `description` (shown to the user). |
| **Recovery** | `undo` | Revert the last file operation inside the project (journaled; reports `restored: false` for a git-ignored file it kept no copy of). |
| **History** | `git_read` | Read-only access to git history (blame, log, diff, search, and an allowlisted read-only `raw`). |
| **Diagnostics**| `read_syslogs`| Structured access to systemd-journald logs (service, level, time window, boot). |
| **Session** | `session_init`/`session_list`/`session_get`/`session_update` | Stateful sessions; `session_update diffs: always\|heuristic\|never` controls agent diff copy. |

## 🏗️ Getting Started

### 1. Installation

> ⚠️ **Important:** Always use `--locked` when installing from git. This pins
> dependency versions to the workspace `Cargo.lock`. Without `--locked`,
> cargo may resolve newer dependencies than the release was tested with.

**Option A: Install via Cargo (Recommended)**
```bash
cargo install --git https://github.com/daryltucker/ivaldi --tag v1.1.0 --locked ivaldi-cli ivaldi-server
```

**Option B: Prebuilt binaries**

Download the archive for your platform (Linux x86_64 and arm64, macOS arm64, Windows x86_64) from the [v1.1.0 release](https://github.com/daryltucker/ivaldi/releases/tag/v1.1.0), or let `cargo-binstall` fetch it:

```bash
cargo install cargo-binstall --locked
cargo binstall --git https://github.com/daryltucker/ivaldi ivaldi-cli ivaldi-server
```

Both install `ivaldi` (the CLI) and `ivaldi-server` (the MCP server) into `~/.cargo/bin`.

### 2. Configure

#### Claude Code (User-Global)

```bash
claude mcp add --scope user ivaldi -- ivaldi-server
```

Ivaldi works where your client was opened: `./` is that directory, and tools stay inside it. Set `IVALDI_ROOT` only to restrict or widen that boundary deliberately (e.g. `IVALDI_ROOT=/projects` in a container, or `/home/you/a:/home/you/b` to span two trees).

#### Claude Desktop
Add this to `claude_desktop_config.json` (use the full path `which ivaldi-server` prints):

```json
{
  "mcpServers": {
    "ivaldi": {
      "command": "/home/you/.cargo/bin/ivaldi-server",
      "args": []
    }
  }
}
```

> **Tip**: Create a `.agentignore` file in your project root to filter out noise (build artifacts, lockfiles, vendored code). `.agentignore` uses `.gitignore` syntax and is respected by the directory tools (`find_files`, `list_dir`, `analyze_dir`, `tree`, `search_code`, `search_text`, `trace_symbol`); pass `respect_agentignore: false` on a call to look past it. `.gitignore` is **not** applied by default — set `IVALDI_ENABLE_GITIGNORE=true` to honour it too in `find_files`, `list_dir` and `search_code` (or pass `enable_gitignore: true` on one of those calls).

Every flag, environment variable and configuration-file key is listed in [`docs/CONFIGURATION.md`](docs/CONFIGURATION.md); running it in Docker is in [`docs/MCP_SERVER.md`](docs/MCP_SERVER.md).

## 📖 Documentation

- [**Agent Guide**](docs/AGENTS.md) - How an agent should use the tools (also [compact form](docs/AGENTS_TINY.md)).
- [**Agent Manual**](docs/MAN_AGENT.json) - Every tool's input schema, generated from the source.
- [**CLI Manual**](docs/MAN_HUMAN.md) - The `ivaldi` command line.
- [**Configuration Reference**](docs/CONFIGURATION.md) - Flags, environment variables, the configuration file and `.ivaldi/`.
- [**Running the Server**](docs/MCP_SERVER.md) - Native and Docker.
- [**Smart Surgery**](docs/SMART_SURGERY.md) - What the edit heuristics do, and when they stay out of the way.
- [**Advisory Catalog**](docs/ADVISORIES.md) - Every advisory message.
- [**ACL Reference**](docs/ACL.md) - Access control via Cedar policies.
- [**Troubleshooting Guide**](docs/TROUBLESHOOTING.md) - Common issues and solutions.
- [**Contributing**](docs/CONTRIBUTING.md) and the [**Changelog**](CHANGELOG.md).

## 🧪 Testing

From a clone of the repository:

```bash
# The complete test suite (all tiers)
make test

# Rust unit and integration tests only
make test-unit
```

---

> *"The best forge is one that shapes metal without scars. Every cut is intentional."*

— Ivaldi, Agent of Precision Operations
