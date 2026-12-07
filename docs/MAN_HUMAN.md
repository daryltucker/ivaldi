# HUMAN MANUAL: ivaldi
Version: 1.1.0

## PHILOSOPHY
`ivaldi` is the scalpel and hammer for file operations. It is designed to be **safe**, **precise**, and **composable**.

While Agents use the MCP server, you (the Human) use the CLI. Both speak the same protocol.

### Smart Hints
Unlike standard tools that just say "No such file", `ivaldi` tries to help:
-   **Missing File?** It checks the parent directory and lists siblings.
-   **Missing Dir?** It shows you what *is* in the parent.
-   **Existing file?** `ivaldi write` **appends** by default (`--force` overwrites). The MCP `write_file` tool is stricter: it refuses (`collision_error`) unless the agent says `overwrite` or `append`.
-   **Atomic, but faithful.** Writes go to a temp file and rename into place, keeping the file's permissions (a script stays executable) and writing through symlinks to the real file. Identical content writes nothing and leaves `undo` alone.

These hints travel in a separate `advisory` array beside the result, so agents can self-correct without parsing error text.

## COMMANDS


### Radar (`find`)
Find files without the noise.
```bash
ivaldi find src "*.rs"      # Find Rust files (respects .gitignore)
ivaldi find . --depth 2     # Shallow search
```

### Microscope (MCP-only `search_code`, `search_text`, `trace_symbol`)
AST code search lives on the MCP server (`search_code` in `docs/MAN_AGENT.json`); the CLI exposes `find`/`read`/`list`. Use `ivaldi find` to narrow scope, then MCP `search_code` with `query` or `category`+`name_pattern`. `search_text` is grep over a tree that honours `.agentignore` (your `grep -rn` minus `target/` and vendored noise; `ivaldi read --grep` is the single-file CLI form). `trace_symbol` follows a name across files (definition, call sites by file, callers, callees) — `vecq refs <name>` is the CLI equivalent. Complex queries timeout after 30s; `IVALDI_SEARCH_TIMEOUT=60` for large codebases.

### Telescope (`read`)
Read files safely.
```bash
ivaldi read main.rs         # Read file (auto-truncates large files)
ivaldi read main.rs --from 10 --to 20  # Read lines 10-20
ivaldi read binary.bin      # Error: Binary file detected! (Use --force to override)
ivaldi read main.rs --query ".functions[]"  # AST-scoped read: each element's exact source text
ivaldi read plan.md --section Title --section Tasks  # One Markdown section (heading path, outermost first)
ivaldi read plan.md --section Title --section Tasks --query ".list_items[]"  # Only the items directly under it
ivaldi read main.rs --grep "^pub fn"  # Pattern-scoped read
```

### Sensors (`list`)
See what's around you.
```bash
ivaldi list .               # List current directory (respects .agentignore)
ivaldi list docs -a         # Show hidden files and dotfiles
```

### Hammer & Scalpel (`write`/`edit`)
Surgical control for the cautious.
```bash
# The Hammer: Atomic writes
ivaldi write config.json "{}"        # Defaults to APPEND if exists
ivaldi write log.txt "entry" --force  # Force OVERWRITE
ivaldi write log.txt "entry" --append # Force APPEND

# The Scalpel: Structural edits (exactly ONE selector per edit)
ivaldi edit src/lib.rs --query ".functions[] | select(.name == 'main')" --replacement "..."  # the element's bytes, nothing around it
ivaldi edit src/lib.rs --query ".functions[] | select(.name == 'dead')" --replacement ""     # delete: element + its doc comment + blank line
ivaldi edit plan.md --query ".list_items[0]" --section Title --section Tasks --replacement "- [x] first item"  # Markdown: scope by heading path
ivaldi edit src/lib.rs --anchor "    old_call();" --replacement "    new_call();"  # literal text, must occur exactly once
ivaldi edit config.txt --grep "old-value" --replacement "new-value"
ivaldi edit notes.md --from 10 --to 12 --replacement "..."
```

### Time Machine (`undo`)
Made a mistake? Revert it. Every write is an event in `.ivaldi/journal.jsonl`;
a file git does not ignore is copied before the write, so `undo` can put it
back. A git-ignored file (`.env`, build output) is journaled but never copied:
`undo` reports `Not restored (not_snapshotted)` and leaves it alone. Undo
never writes outside the project.
```bash
ivaldi undo                 # Revert the last file operation (and log the revert)
```

### Status (`status`)
Check version and configuration.
```bash
ivaldi status               # Version + modules + project root (+ config file if set)
```

## COMPOSABILITY (The Power Move)
`ivaldi` loves `vecq`. Use JSON output (`--json`) to pipe data between them. Every `--json` response has the same shape: `isError`, `content` (the result), `ui_diffs`, `advisory`, and `error` when it failed.

### Example 1: Syntax Highlight Found Files
Find all Rust files and syntax-highlight them with `vecq`.
```bash
ivaldi find src "*.rs" --json | jq -r '.content[].path' | xargs -n1 vecq syntax
```

### Example 2: One Element of a Large File
Read just the struct definitions of a file, as written, without the rest of it.
```bash
ivaldi read src/args.rs --query '.structs[]' --json | jq -r '.content.content'
```

### Example 3: The "Agent View"
Simulate what the Agent sees (JSON structure).
```bash
ivaldi list . --json | jq .
```
Output:
```json
{
  "isError": false,
  "content": [
    { "name": "Cargo.toml", "path": "Cargo.toml", "is_dir": false, "is_symlink": false, "size": 1234, "modified": 1796635112 }
  ],
  "ui_diffs": [],
  "advisory": []
}
```