# AGENT INITIALIZATION CHECKLIST

Welcome to **ivaldi-mcp**. Follow this checklist to operate with precision, safety, and correctly prioritized tooling.

**The product statement:** you address *things* — a function, a list item under a heading, a symbol — never positions. Line numbers appear in responses for the human reading along; you never need to send one.

## 0. MCP Initialization (Session Setup)

When an MCP client connects to Ivaldi, it sends an `initialize` request. This is optional but recommended:

**What it does:**
- Sets `./` — the base for every relative path — to the directory the client opened Ivaldi in, unless `initializationOptions.project_root` names another. There is no upward search for `.git/` or `Cargo.toml`.
- Attaches a named session if `initializationOptions.session_id` is given (kept in `./.ivaldi/session.toml`); otherwise uses a fresh in-memory session that writes nothing.
- Returns session metadata: `id`, `cwd` (`./`), `project_root` (where `.ivaldi/` lives), timestamps, `label`

**Paths:** a relative path joins `./` and nothing else. Every path — relative or absolute — must stay inside the root: `IVALDI_ROOT` if set (`:`-separated for several trees), otherwise the project root. `..` and symlinks cannot step outside it; a path outside is refused with `outside_root`, never looked up elsewhere. `run_command` starts inside the root, but the program it runs is not confined by this check (use `--exec-sandboxing` for that).

**Why it matters:**
- Provides context about the project structure
- Enables session-specific state tracking
- Opens the project journal (`.ivaldi/journal.jsonl`): every write and command is an event; files git does not ignore are snapshotted for `undo`

**When to call it:**
- At the start of a new agent session
- When switching to a different project context
- Optional but recommended for full functionality.

> **Note**: Ivaldi gracefully handles missing initialization - tools work without it using defaults.

## 1. Exploration (The Radar)
- [ ] **Map**: Use `list_dir(path)` to understand local structure and metadata.
- [ ] **Ingest**: Use `read_file(path)` to explore content.
    - *Tip*: If >1000 lines, use `query` (an element) or `section` (a Markdown heading path) before `from_line`/`to_line`.
    - `read_file --query` returns each element's exact source text — what `edit_file --query` will replace. Elements that call other symbols come with a `calls` advisory: follow one with `trace_symbol`.
- [ ] **Batched Ingest**: Use `read_files([paths])` when reading multiple related files to save context.

## 2. Mutation (The Scalpel)
- [ ] **Prefer Structural Edits**: Always try `edit_file(path, replacement, selector)` first — exactly ONE selector: `query` (AST) | `anchor` (literal, must occur once) | `grep` (single line) | `from_line`/`to_line` (range).
    - *Example*: Use `vecq` patterns like `.functions[] | select(.name == "target")`.
    - *Markdown Example*: `.list_items[1]` with `section: ["Title", "Tasks"]`, or `.headers[] | select(.name == "Title")`.
- [ ] **Fallbacks**: Use `grep` or `from_line`/`to_line` only if AST matching is impossible.
- [ ] **Full Overwrites**: Use `write_file(path, content)` only for new files or complete refactors.

### edit_file Selector Guide

| Selector | When to Use | Example |
|----------|-------------|---------|
| `query` (AST) | Editing functions, classes, structured code blocks. You know the symbol name. | `query=".functions[] \| select(.name==\"main\")"` |
| `query` + `section` (Markdown) | Editing a list item, paragraph or table under a heading. | `query=".list_items[0]"`, `section=["Title","Tasks"]` |
| `anchor` (literal) | You know the exact text to replace (multi-line supported). Parser-independent — works in any file type. Must occur exactly once. | `anchor="    old_call();\n    cleanup();"` |
| `grep` (regex) | Matching a specific line pattern. **Single-line replacements only**. | `grep="^TODO:"` |
| `from_line/to_line` | You've viewed the file and know the exact range. Non-code files (config). | `from_line=10, to_line=15` |

> **⚠️ Note**: Provide exactly ONE selector. `grep` replaces exactly ONE matched line. For multi-line edits, use `anchor`, `from_line/to_line`, or `query`.
> **`anchor` semantics**: this is the codified `assert old in s; s.replace(old, new, 1)` — exact text match (whitespace included), replaced verbatim with no indentation heuristics. Zero matches or 2+ matches refuse the edit and return the actual source lines around the best candidate, so the retry needs no re-read.

### `query` edits are byte-exact (the element, not its lines)

A `query` resolves to the element's exact bytes from vecq's source span, so:
- Neighbours are never touched: a Markdown item's siblings and the paragraph after the list stay byte-identical; a JSON pair is replaced as written.
- **Symmetric read/write**: write the element exactly as `read_file --query` returned it. A method inside `impl`/`class` starts after its indent on the first line and keeps the file's indent on the rest — no indentation healing runs on `query` edits. One trailing newline on the replacement is dropped (the element never includes its own line ending); a trailing `,`/`;` the file already has after the element is dropped and reported (`separator_trimming`). A replacement whose continuation lines sit left of the element it replaces (a "naked" body) is still written exactly as sent, and reported as an `indent_mismatch` Warning — plain edits never re-indent.
- **Delete** = empty replacement: removes the element with the blank line and doc comment it owns, and its line ending. The diff shows the comment going.
- The response carries an `edited` advisory (`{element, line_start, line_end, column_start}`) for the human; an element vecq returns without a span is a loud refusal (`missing_span`), never a line fallback.

### Markdown addressing — section path first, item text second, never lines

Every Markdown element knows the headings above it. Address content by heading path:

| Goal | Tool | Address |
|---|---|---|
| Tick "second item" under Title/Tasks | `toggle_checkbox` | `pattern="second item"`, `section=["Title","Tasks"]` |
| Add a bullet at the end of Title/Tasks' own list (before any subsection) | `append_to_section` | `section=["Title","Tasks"]`, `position="end"`; to add under a subsection, address it: `section=["Title","Tasks","Sub"]` (a header string like `"## Tasks"` still works) |
| Read a whole section | `read_file` | `section=["Title","Tasks"]` (no `query`) |
| Edit the first item of a section | `edit_file` | `query=".list_items[0]"`, `section=["Title","Tasks"]` |
| Count list items in a section | `search_code` | `category="list_items"`, `section=["Title"]` |

A `section` that matches no heading is refused with the heading paths the file has; a text match that hits two items (one per section) is refused with each item's section. `slice_codebase` lens `docs` lists every Markdown element with its `crumbtrail` (`Title > Tasks`).

### Multi-edit (`edit_files`) — resolve-then-apply

All selectors in a batch resolve against the **original** file content, then apply in one pass. Line-addressed edits to the same file are safe: an earlier edit can never shift a later edit's line numbers. Any bad selector refuses the whole batch (nothing written); overlapping regions are a hard error. Each written file is one undoable operation.

### Markdown AST Schema
> **Important**: When editing Markdown files, the AST field names differ from code files:
> - Headers: `.name` (the heading text), `.content` (as written, `## Tasks`), `.attributes.level`, `.attributes.heading_path`
> - List Items: `.content`, `.attributes.task`, `.attributes.checked`, `.attributes.heading_path`
> - Code blocks: `.content` is the block as written; `.attributes.language`, `.attributes.code` (the code alone)
> - Paragraphs: `.content` as written; `.attributes.text` is the rendered prose. Links/images: `.attributes.url`.
>
> Full field reference: `docs/MAN_AGENT.json` (`edit_file`/`search_code` schemas, build-generated from doc-comments), and `vecq man --agent`.

## 3. Deep Analysis (The Microscope)
- [ ] **Full Picture First**: Use `slice_codebase(path, lenses=[...])` to understand a directory in one call — one walk, one AST parse per file, projected through lenses:
    - `tree` — annotated file tree (per-file functions/structs/imports/variables/todos/complexity, or `ast: null` + reason for unsupported types)
    - `structural` — flat symbol list; every element carries `file`/`line_start`/`line_end`/`crumbtrail` so `read_file`/`edit_file` can drill in directly
    - `docs` — markdown structure per file, every Markdown element with its section `crumbtrail`, and undocumented `pub` items (documentation debt)
    - `dependency` — architecture graph (JGF) + Mermaid diagram + entry points
    - `shape` — size/language/depth histograms + largest files
    - `churn` — git hotspots (commits, authors, age)
    - *Caps*: `limit`/`offset` per lens; advisories report `Scanned N / Returned M` and truncation.
- [ ] **Annotated Tree**: Use `tree(path)` (alias of `analyze_dir` with `with_ast: true`) as the meaningful replacement for `tree -L`.
- [ ] **Project Structure**: Use `analyze_dir` for a high-level recursive summary; `analyze_file` for one file (symbols, dependencies, TODOs in element-owned comments, variables, the module scope's calls).
- [ ] **Search text, don't shell out to grep**: `search_text(path, pattern)` is regex over every file under a path, grouped by file, each match with its line and a numbered context window. It walks like every other directory tool: `.agentignore` respected by default (pass `respect_agentignore: false` to look inside build output or vendored code — it is a noise filter, not a security boundary), hidden entries skipped, binary and >10 MB files skipped and listed. `glob` narrows by file name, `ignore_case`, `limit`/`offset` page. Use it for literal strings, error messages, config keys, comments; use `trace_symbol` for symbols and `search_code` for elements. Zero matches while a `.agentignore` applies come with a note that excluded files were not searched; a project with no `.agentignore` whose walk hit build output or lockfiles is told so once (`agentignore_missing`, naming what it saw).
- [ ] **Follow a symbol, don't grep**: `trace_symbol(path, name)` returns the definition(s), every call site and import grouped by file (with enclosing scope and the call text), the callers, and what the definition calls; `hops: 2` adds callers of callers. Name-based: `x.alpha()` is a use of `alpha` whatever `x` is — the `crumbtrail` tells you which.
- [ ] **Code Intelligence**: Use `search_code` to find functions, classes, or references. Friendly-mode results carry `calls` as callee names (no `strings[]`) — enough to `trace_symbol` the next hop; the full call objects are one power query away (`.functions[] | .calls`). It walks like every directory tool: `.agentignore` by default, `.gitignore` only with `enable_gitignore: true`.
    - *Friendly Mode (Code)*: `category="functions", name_pattern=".*controller"`
    - *Friendly Mode (Markdown)*: `category="headers"` or `category="list_items"` (+ `section=[...]`)
    - *Categories*: code `functions`, `classes`, `structs`, `enums`, `traits`, `implementations`, `interfaces`, `namespaces`, `imports`, `variables`, `module`, `blocks`; data `pairs`, `objects` (JSON), `tables`, `entries` (TOML/YAML); Markdown `headers`, `list_items`, `lists`, `code_blocks`, `paragraphs`, `links`, `images`. There is no comments category — comments are trivia owned by elements, not elements.
    - *Power Mode*: `query=".functions[] | select(.attributes.visibility == \"pub\")"`; `query=".functions[].calls[].callee"`
    - *Power Mode (Markdown)*: `query=".headers[] | select(.attributes.level == 2)"`
    - **⚠️ Note**: Complex AST queries may timeout. Use `IVALDI_SEARCH_TIMEOUT=60` for large codebases or complex queries.
    - Results never carry byte offsets; lines are for you to read, not to send back.

## 4. System Observation (The Black Box)
- [ ] **History**: Use `git_read(action="blame|log|diff")` to understand *why* code changed.
- [ ] **Runtime**: Use `read_syslogs` to debug service behavior (Linux with systemd): `service`, `level`, `pattern`, `since` (`10m`, `2h`, `3d` or an RFC 3339 time) and `boot` (`current`, `previous` or a boot ID); newest entries first.

## 5. The Third Channel (Advisories)
- [ ] **Scan Responses**: Always check the `advisory` array for coaching.
- [ ] **Heeding Warnings**:
    - `⚠ GitAwareness`: Don't ignore git-ignore warnings unless necessary.
    - `ℹ SyntaxGuard`: `syntax_valid: false` names the error count and the first error's line — fix before moving on. `true` means vecq counted zero syntax errors, not merely that it parsed.

### Diffs, run_command visibility and policies
- `session_update` accepts `diffs: always|heuristic|never` — agent copy of `ui_diffs` is heuristic-gated by default (you see the diff only when ivaldi changed something you didn't author); user/UI copy is unconditional via MCP `annotations.audience: ["user"]`.
- `run_command` REQUIRES `description` (one-line what+why, e.g. "List failing tests in ivaldi-core") — it is what the operator sees in UI/logs alongside `$ cmd args`. All tools carry `title/readOnlyHint/destructiveHint` annotations.
- Cedar: `forbid` rules in `.ivaldi/policies/*.cedar` refuse file-mutating tools (permit-all base; fails closed on evaluation errors, and at load — a policy set that will not load refuses server startup, naming the offending file). `run_command` gate is `Action::"exec"`.
- Retired: `edit_json` is gone — use `edit_file --query` with `.pairs[]`/`.objects[]` selectors.

## 6. Operational Excellence
- [ ] **No Guessing**: Never attempt to write to a path you haven't verified exists or is intended.
- [ ] **Event Journaling**: every write and command is journaled with the tool, selector and parameters that made it; files git does not ignore are backed up first. Use the `undo` tool for recovery — it reports `restored: false` for a git-ignored file (no copy was kept) and never writes outside the project.
- [ ] **Read the Spec**: If in doubt, consult [`MAN_AGENT.json`](./MAN_AGENT.json) (build-generated tool schemas; `CONFIGURATION.md` for ENV/flags).

## 7. Error Codes (the `error.code` vocabulary)

Every refusal is `isError: true` with `error: {code, message, hint?, context?}`. The codes, and what to do:

| Code | Meaning | What to do |
|------|---------|------------|
| `invalid_arg` | A wrong, missing, misspelled or unknown argument; also an unknown tool. Nothing ran. | Fix the call; the message names the field and the accepted ones. |
| `file_not_found` | The path (named in the message) does not exist. | Check the path; a sibling-typo hint may be attached. |
| `outside_root` | The path resolves outside the root (`IVALDI_ROOT`, else the project root). | Stay inside the root; Ivaldi never looks elsewhere. |
| `permission_denied` | The OS refused. | A crime-scene advisory describes the parent/owner. |
| `policy_deny` | A Cedar `forbid` (or a policy engine failing closed); context `{"policy":"cedar-denied"}`. | The operator forbade it; do not retry elsewhere. |
| `collision_error` | `write_file` on an existing file without `overwrite`/`append`. | Say which you mean. |
| `query_error` | A vecq query failed or matched nothing; an edit selector (`query`, `anchor`, `grep`) matched zero or several sites (the context lines and candidate sites are attached); a symbol to rename was not found. | Broaden or correct the selector; pick a unique anchor or scope with `section`. |
| `no_matches` | `read_file --query` matched no element. | Try a broader query. |
| `binary_detected` / `file_too_large` / `content_too_large` | Read shields (binary content; >10 MB; an analysis over `limit`/`IVALDI_MAX_CONTENT`). | `force: true` only when you mean it; raise or drop the limit. |
| `read_error` / `parse_error` / `runtime_error` | A file could not be read; vecq could not parse it; the parser runtime failed. | Read the message; check the file type. |
| `transaction_failed` | A multi-file batch failed mid-write and was rolled back. | The message names the cause; nothing stays half-applied. |
| `undo_error` | The file changed since the operation; undo refused. | Inspect the file; undo guards with checksums. |
| `refactoring_error` | A rename could not be made safe (e.g. a file under the scope could not be parsed). | Narrow the scope or fix the file. |
| `execution_failed` | `run_command` could not spawn or timed out. | See the message. |
| `git_error` / `syslog_error` / `journal_error` / `regex_error` / `session_error` / `serialization_error` / `io_error` | The named subsystem failed; the message carries the detail. | Read the message. |
| `internal_error` | A failure inside Ivaldi itself. | Report it with the message. |

---
**Protocol**: precision > volume. Minimize context drift by being surgical.
