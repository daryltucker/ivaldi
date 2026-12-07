# Changelog

## v1.1.0

Semantic addressing is the product: agents edit functions, sections and
symbols, never positions. Built on vecq 1.2.0's source-span contract.

### Upgrading from v1.0.x

Reconnect (or restart) your MCP client after installing, so it fetches the
new tool schemas: a cached v1.0.x schema sends arguments v1.1.0 refuses.

| What changed | What to do |
|---|---|
| Unknown or misspelled arguments are refused (`invalid_arg`), no longer ignored | Send only the arguments the served schema lists |
| `run_command` requires `description` | Pass a one-line what-and-why with every call |
| `edit_json` is removed | `edit_file` with `query: ".pairs[] \| select(.name == \"key\")"` (or `.objects[]`) |
| `undo` takes no `path` | Call it with no arguments; it always uses the project journal |
| `session_init` takes `cwd` (was `root`) | Rename the argument |
| `./` is the directory the client opened Ivaldi in; there is no upward search for a project root and no fallback to `IVALDI_ROOT` or `$HOME` | Open the client in the project, or pass `initializationOptions.project_root` / `session_init` `cwd` |
| `IVALDI_ROOT` is a ceiling: every path must stay inside it (`outside_root` otherwise) | Set it only to restrict or widen the boundary; leave it unset normally |
| `write_file` refuses `overwrite` and `append` together | Choose one |
| `read_files` returns an ordered array of `{path, result}` | Read results by position or by `path` |
| `rename_symbol` reports `files_journaled` (was `backups_created`) | Rename the field you read |
| `git_read` is one flat object: `action` plus that action's fields; `raw` runs only read-only subcommands | Send the flat form |
| A `.ivaldi/policies/` directory whose policy set will not load stops the server at startup | Fix or remove the named `.cedar` file |
| `--api-key` / `IVALDI_API_KEY` are gone (they did nothing) | Remove them from your configuration |

### Added
- **Byte-span editing**: `edit_file --query` (and `edit_files`,
  `rename_symbol`) splice the element's exact bytes from vecq's source span.
  A Markdown item's neighbours and the paragraph after a list stay
  byte-identical; a method inside `impl`/`class` keeps its indentation; a
  JSON pair is replaced as written. Read and write are symmetric: write the
  element exactly as `read_file --query` returns it. An empty replacement
  deletes the element with the doc comment and blank line it owns. An
  element without a span is refused (`missing_span`), never spliced by line.
  Edits report where they landed (`edited`: element, lines, column).
- **Markdown sections as addresses**: `section: ["Title", "Tasks"]` on
  `toggle_checkbox`, `append_to_section` (array or header string),
  `edit_file` (scopes `query`), `read_file` (alone: the section's text) and
  `search_code`; CLI `--section` on `read`/`edit`. A path not in the file is
  refused with the paths that are. `append_to_section position: end` lands
  after the section's own content, before its first subsection (add to a
  subsection by its own path). `slice_codebase` lens `docs`
  lists every Markdown element with its section `crumbtrail`.
- **`search_text`**: regex over every file under a path, grouped by file
  with numbered context, walking like every other directory tool
  (`.agentignore` on by default and bypassable, hidden skipped, binary and
  >10 MB files skipped and listed, `glob`, `ignore_case`, `limit`/`offset`).
  The replacement for `run_command grep -rn`, which dumped build output and
  vendored code on the agent.
- **`trace_symbol`**: follow a name across files without grep — definitions,
  call sites and imports grouped by file (enclosing scope + call text),
  callers (`hops: 2` adds callers of callers) and the definition's callees.
  `read_file --query` results carry a `calls` advisory to hop from.
- `slice_codebase`: six lenses (tree, structural, docs, shape, churn,
  dependency) over one walk and one AST parse per file; every element is
  addressable by `file` + `line_start`/`line_end`.
- `tree`: annotated directory tree (alias of `analyze_dir` with `with_ast`
  on by default) — the meaningful replacement for `tree -L`.
- `anchor` selector on `edit_file`/`edit_files` and CLI `--anchor`: literal
  text (multi-line supported) that must occur exactly once; replaced
  verbatim with no heuristics. Exactly one selector per edit is now enforced.
- Failure context on every edit refusal: ±5 numbered source lines around the
  best candidate (±2 around each of the first 5 ambiguous matches).
- Edit diffs routed: the user/UI always receives the diff
  (MCP `annotations.audience: ["user"]`); the agent receives it when a
  heuristic changed something it didn't author, or per session
  `diffs: always|heuristic|never` (`session_update`).
- Cedar policy enforcement: `forbid` rules in `.ivaldi/policies/*.cedar`
  now refuse file-mutating tools (permit-all base; fails closed on
  evaluation errors, and at load — a policy set that will not load
  refuses server startup). `run_command` keeps its `Action::"exec"` gate.
- `run_command` `description` argument (operator-facing one-liner) plus a
  user-audience `$ cmd args — description` line in each response; all tools
  carry MCP annotations (title, readOnlyHint, destructiveHint).
- Server `initialize` now ships `instructions` naming `.ivaldi/`
  (journal.jsonl, backups/) for discoverability.
- `separator_trimming` heuristic: a replacement ending with the `,`/`;` the
  file already has after the element loses the duplicate and says so.
- Journal entries record the tool and selector kind that produced them.
- `analyze_file`/`analyze_dir`/`tree` count variables and surface the
  module scope's calls and Python module-level blocks.
- `--enable-gitignore` / `IVALDI_ENABLE_GITIGNORE=true` on the server:
  `find_files`, `list_dir` and `search_code` honour `.gitignore` as well as
  `.agentignore`. Off by default, as before.
- `read_syslogs` `since` takes any duration (`90s`, `10m`, `2h`, `3d`) or an
  RFC 3339 timestamp; `boot` takes `current`, `previous` or a boot ID.

### Changed
- `edit_files` is now **resolve-then-apply**: every selector (including
  line numbers) resolves against the ORIGINAL file content, then all edits
  apply in one descending pass. A bad selector refuses the whole batch
  (nothing written; the error names the failing edit 1-based — "Batch
  refused at edit #2" is the SECOND edit in `edits[]`); overlapping edits
  are a hard error; each written file is one undoable operation.
- `query` edits no longer run indentation healing or anchor trimming (those
  stay on `grep`/`from_line` edits): the element's bytes are the contract.
- `SyntaxGuard` is honest: `syntax_valid` comes from vecq's
  `metadata.syntax_errors` (tree-sitter never fails a parse); the advisory
  names the count and the first error's line (Python, whose parser refuses
  instead, reports the line it names). A broken file is a Warning
  (was Info), reported once per write and never on a read (it ran twice per
  write and parsed every read).
- A `query` edit whose replacement body sits left of the element it replaces
  is written exactly as sent and reported (`indent_mismatch` Warning); plain
  edits never re-indent.
- `search_code` friendly mode returns `calls` as callee names and no
  `strings[]` (a two-function result was ~2.5× the size of the bodies); power
  mode returns exactly what the query selects.
- `search_code` walks like every directory tool: `.gitignore` only with the
  new `enable_gitignore: true` (it was always applied, contrary to its own
  description, hiding gitignored directories).
- Directory walks (`search_text`, `search_code`, `trace_symbol`) say when
  zero matches may be hiding in `.agentignore`-excluded files, and, once per
  project, when no `.agentignore` exists and the walk hit build output or
  lockfiles (`agentignore_missing`).
- An `anchor` miss that differs only in leading whitespace says so
  (`whitespace_only`, pointing at the line); matching stays exact. Text
  selector refusals report the file's real type (was always `text`).
- `toggle_checkbox` near-miss suggestions carry the item's section path.
- `trace_symbol` lists only scopes that call the symbol as callers (an import
  alone no longer counts).
- `search_code` categories are the keys vecq emits: `variables`, `module`,
  `blocks`, `enums`, `traits`, `implementations`, `interfaces`,
  `namespaces`, `pairs`, `objects`, `tables`, `entries`, `lists` added;
  `comments` removed (never emitted); singular names accepted. Results never
  carry byte offsets.
- Edit refusals list visibility/parent from where vecq puts them
  (`attributes.visibility`, `crumbtrail`) and cover every file type's
  elements (JSON pairs, TOML tables, Bash variables, …).
- `toggle_checkbox` rewrites the item's own bytes (no regex over the line);
  identical items in different sections are disambiguated by `section`.
- vecq / vecdb-common pinned to v1.2.0.
- **`./` is where the client opened Ivaldi**, unless
  `initializationOptions.project_root` or `session_init`'s `cwd` names
  another directory. A relative path joins `./` and nothing else; the
  fallthrough to the project root, `IVALDI_ROOT` and `$HOME` is gone.
- **`IVALDI_ROOT` is a ceiling, not a lookup tier**: every tool path —
  relative or absolute, `path`, `paths[]`, `edits[].path`, `run_command`'s
  `cwd`, git paths — must canonicalise inside it (`:`-separated for several
  trees; unset = the project root). `..` and symlinks cannot step out; a path
  outside is refused with `outside_root`. The container image's working
  directory is now `/projects`, inside its `IVALDI_ROOT`.
- Sessions: an unnamed client gets a fresh in-memory session (nothing
  written); named sessions live in the project's `.ivaldi/session.toml`
  (`session_list` is per project). `session_init` takes `cwd` (was `root`)
  and honours `auto_create: false`. Session metadata reports `cwd` and a
  never-null `project_root`.
- Mutations journal into `<project_root>/.ivaldi/` — never a directory found
  by walking up from the edited file — and `undo` reads that same journal.
- The policy gate checks every file a call touches (an `edit_files` batch was
  checked against the working directory only).
- `serverInfo.version` and the startup log carry build identity:
  `1.1.0+<sha>[-dirty]` unless the build is a clean tagged commit.
- **The journal is an event log; the snapshot is gated by git ignore.**
  Every file write and every `run_command` is one line in
  `.ivaldi/journal.jsonl` carrying the tool, selector and the call's
  parameters (`exec` events record command, args, cwd, description, exit
  code — never undoable). A pre-write copy is kept only for a file git does
  not ignore: an ignored path (`.env`, `secrets/`, build output) is journaled
  with every string parameter reduced to length+sha256 and never copied
  into `.ivaldi/backups/` (`snapshot_skipped` advisory); without a
  repository everything is snapshotted. `undo` returns `{restored, reason}`
  and consumes an unsnapshotted or outside-project entry without touching
  the file. `.ivaldi/` is `0700`/`0600` and self-ignoring
  (`.ivaldi/.gitignore` = `*`); the newest `IVALDI_JOURNAL_KEEP` (100)
  operations are kept and orphaned backups pruned. A failed `edit_files` or
  `rename_symbol` batch rolls back from the bytes it read.
- **Unknown arguments are refused, never dropped.** Every tool's arguments
  are strict: a misspelled or renamed key (`prevew`, `root`) is `invalid_arg`
  naming the tool, the key and the accepted keys, and nothing runs. A bad
  argument or unknown tool is `invalid_arg`, not `internal_error`.
- `git_read` is one flat object: `action` plus that action's fields, so the
  served schema is the type; a missing per-action field (`diff` without
  `from`) is refused naming both; the description lists each action's
  arguments.
- `run_command` requires a non-blank `description` at the type level
  (served `required` included).
- `write_file` refuses `overwrite` + `append` together; the description says
  what each flag does (the old text claimed an implicit append that never
  existed).
- A Cedar refusal is `policy_deny` with `{"policy":"cedar-denied"}` on every
  gate (file tools and `run_command` alike); the MCP error object carries
  `hint` and `context`.
- The served schema has no `allOf`/`$ref` wrapper on any field (definitions
  are inlined) — the shape a client stringified an array argument against.
- `read_files` returns an ordered array of `{path, result}`, in the order
  asked, instead of a map.
- `rename_symbol`'s `scope` is an enum (`file` default, `directory`,
  `project`); `symbols_renamed` is the true site count; the result lists
  the files and sites.
- `rename_symbol`'s result field `backups_created` is now
  `files_journaled`: it counted files written, not disk snapshots — a
  git-ignored target is journaled (parameters hashed) but never copied
  into `.ivaldi/backups/`, so the old name claimed backups the snapshot
  gate never made. The counter is the journal events the rename created,
  one per written file; a failed batch still rolls back from the bytes it
  read, git-ignored files included.
- `edit_file` preview reports `lines_added`/`lines_removed`/`lines_changed`
  from the hunks and no longer repeats the diff as 500-character previews.
- `search_code` power mode runs the query per file and skips files without
  the selected elements (counted in an advisory) instead of aborting.
- `trace_symbol` callees resolve by qualifier and enclosing scope within the
  caller's language; several candidates are `ambiguous` with a count, not a
  list of strangers; `limit` caps callees too.
- `analyze_file` lists Markdown headers and list items as written, spells
  functions in the file's language (`def`/`func`/`function`/`fn`), carries
  Markdown counts in `ast`, and reports a cut list in a `truncated` field.
- `session_get` carries the served build identity; `last_active` moves on
  every tool call.

### Fixed
- **One malformed `.cedar` file silently disabled the entire policy set**
  (valid `forbid` rules included) and every mutating tool was permitted:
  a policy load error fell back to a permissive engine with nothing but a
  log line, while the docs promised the gate fails closed. Loading now
  fails closed at both ends — a policy directory that exists but whose
  set will not load refuses server startup (non-zero exit), and the error
  names the policy directory and the offending file. "No policy directory
  → permit-all" is the documented default and is unchanged. Present since
  v1.0.0.
- **`IVALDI_ENABLE_GITIGNORE` was documented but never read**: setting it
  changed nothing (only a configuration file's `enable_gitignore` did). The
  server now reads it.
- **`read_syslogs` `since` returned the wrong window**: it seeked to the
  start of the window and then read *backwards*, returning entries older
  than the window; any value other than `5m`/`10m`/`30m`/`1h`/`1d` was
  silently ignored and returned nothing. It now returns the newest entries
  inside the window, and refuses a value it cannot parse (`invalid_arg`).
- **`read_syslogs` `boot` was advertised but never applied.** It now filters
  to that boot.
- `run_command`'s policy gate failed every call whose command name held a
  `"` or `\` (the name was not escaped into its Cedar id), even with no
  policy; and an evaluation failure there was a generic error. Names are
  escaped like file paths, and a failed evaluation is `policy_deny`, as on
  every other gate.
- `rename_symbol` rewrote string literals that mentioned the symbol
  (`"helper in body string"` → `"helper_v2 …"`); it now replaces only
  outside vecq's string spans and comment trivia, on identifier boundaries.
- `rename_symbol` with `scope` omitted renamed the definition's span alone
  and reported success, leaving every caller broken; omitted is file scope
  and renames every reference in the file. `directory`/`project` scopes,
  advertised but unimplemented, now rename across files atomically with the
  trace walk; a directory with `file` scope is a structured refusal.
- `append_to_section` refused its documented array `section` through MCP
  clients that stringify array arguments; the stringified form is accepted.
- `read_syslogs` reported every timestamp as `"unknown"` (the native
  `__REALTIME_TIMESTAMP` field is not served by `get_data`); timestamps are
  real RFC 3339 from the typed accessor.
- `analyze_dir` `dir_count` counted the analyzed root itself.
- `list_dir`/`find_files` on a missing path returned an empty success; a
  malformed glob fell back to substring matching; `read_file`'s missing-file
  error carried no path and its truncation advisory named CLI flags.
- A bogus `read_syslogs` service and a non-matching `git_read log` pathspec
  returned bare empty results — a wrong filter looked exactly like "nothing
  exists". Both now carry an advisory naming the filters that matched
  nothing and why each is suspect. An unfiltered empty stays quiet.
- `slice_codebase`'s advisory said "Returned 0 results" over a populated
  tree and silently ignored `limit` on the tree lens.
- `analyze_file` doubled Markdown markers (`# ## Tasks`), counted no tab
  indentation, and put a `"... (truncated)"` string inside the symbols list.
- The CLI's relative paths were journaled relative, so `ivaldi undo` could
  not find the file; the journal records absolute paths.
- **Every write reset the file's mode to 0600** (the atomic temp file's
  mode): an edited script lost `+x`, a shared config became owner-only. The
  original permissions are now kept (new files get the umask default), and
  ownership where the OS allows (otherwise an `ownership_changed` Warning).
  Present since v0.9.0.
- **Writing through a symlink replaced the link with a regular file** and
  left the real file untouched. Writes now follow the link chain to the real
  file; the link survives. A file with other hard links is reported
  (`hard_links_detached`).
- An edit or write with identical content was journaled as an update, so the
  next `undo` reverted nothing; it is now reported `unchanged` and not
  journaled.
- `rename_symbol` was advertised in `tools/list` but had no dispatch arm —
  every call returned "Tool not found". Now wired.
- `rename_symbol` de-indented a nested method (whole-line splice); it now
  replaces inside the element's span only.
- `toggle_checkbox` and `append_to_section` were dispatched but never
  advertised — now present in `tools/list` with schemas.
- `analyze_file` TODO count was always 0 (read a `comments` key vecq never
  emits); TODO/FIXME/XXX are now read from element-owned comments.
  `code_blocks[].language` read the wrong key.
- HTTP server shuts down gracefully on SIGINT/SIGTERM.
- **Every unnamed client shared one persisted `default` session, and its
  stored root beat the real working directory**: a server opened in one
  project resolved relative paths against whichever directory first created
  that row. A relative path could also fall through to `$HOME` (a relative
  `.bash_aliases` read `~/.bash_aliases`) or to the parent repository's copy
  of a file that existed in the working directory.
- `edit_files` (`edits[].path`) and `read_files` (`paths[]`) read relative
  paths against the server process's directory, not the session's.
- `git_read` `log`/`blame`/`diff`/`search` with a `path` silently matched
  nothing (`log` returned `[]`, `blame` errored): paths reached git2 absolute.
- **`edit_files` ignored `preview: true` and wrote every file**, answering
  with the same paths and diffs a preview would. A batch with `preview: true`
  on every edit now writes and journals nothing and returns each file's
  combined diff; mixing `true` and `false` is refused.
- `edit_files` refusals named the failing edit with a 0-based index ("edit
  #1" for the second edit); edits are now counted from 1 — "Batch refused
  at edit #2" means the SECOND edit in `edits[]`.
- **`git_read` `raw` ran any git command** — `checkout`, `reset --hard`,
  `push` — in the server's working directory, outside every policy gate,
  under a tool documented as read-only. It now runs only allowlisted read
  subcommands, in the project repository, and refuses global options and
  options that write files or run programs (including abbreviations and
  bundled short options) before anything runs; git is invoked with
  `--no-pager --no-optional-locks`, fsmonitor and external diff off.

### Removed
- `undo`'s `path` argument (it only anchored the removed upward search; undo
  always uses the project journal).
- Upward project-root discovery (`.git`/`Cargo.toml`/… marker walk).
- `edit_json`: it rewrote whole documents. vecq's JSON spans make
  `edit_file --query` surgical; use `.pairs[]`/`.objects[]` selectors
  instead.
- `--api-key` / `IVALDI_API_KEY` (server and CLI) and the configuration
  file's `api_key` and `config_path` keys: accepted, never used.
