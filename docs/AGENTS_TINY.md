# PROTOCOL: IVALDI_MCP_V1 (TINY)
# CTX: HIGH_DENSITY_INSTRUCTION_SET

## 1. DISCOVERY (READ-ONLY)
| OP | TOOL | ARGS | RET | COST |
|:---|:---|:---|:---|:---|
| `SCAN` | `analyze_dir` | `path="."`, `max_depth=N` | `Tree` | LOW |
| `FIND` | `find_files` | `pattern="*.rs"`, `path="."` | `[Path]` | LOW |
| `MAP` | `list_dir` | `path="."` | `[{Meta}]` | LOW |
| `PEEK` | `read_file` | `path`, `from_line`, `to_line` | `blob` | MED |
| `PEEK:EL` | `read_file` | `path`, `query` (element text, exact bytes) | `blob+calls` | LOW |
| `PEEK:SEC` | `read_file` | `path`, `section=["Title","Tasks"]` (Markdown) | `blob` | LOW |
| `Q:AST` | `search_code` | `query=".functions[] \| select(.name=='main')"` | `[Node]` | HIGH |
| `Q:LZ` | `search_code` | `category="functions"`, `name_pattern="main"`, `section=[..]` | `[Node]` | MED |
| `GREP` | `search_text` | `path`, `pattern` (regex), `glob`, `context_lines`; `.agentignore` on by default, `respect_agentignore=false` to bypass | `{files:[{file,matches}]}` | LOW |
| `TRACE` | `trace_symbol` | `path`, `name`, `hops=1\|2` | `{defs,refs,callers,callees}` | MED |
| `SLICE` | `slice_codebase` | `path`, `lenses=[tree,structural,docs]` | `[Lens]` | LOW |
| `TREE` | `tree` | `path="."` | `Tree+AST` | LOW |
| `GIT` | `git_read` | `action="blame\|log\|diff\|search"` | `GitObj` | MED |
| `LOGS` | `read_syslogs` | `service="foo"`, `level="error"`, `since="2h"`, `boot="current"` | `[Log]` | LOW |

> **⚠️ Note**: AST queries may timeout on large codebases. Use `IVALDI_SEARCH_TIMEOUT=60` for complex searches.

## 2. MUTATION (STATE-CHANGE)
| OP | TOOL | ARGS | SAFETY | UNDO? |
|:---|:---|:---|:---|:---|
| `NEW` | `write_file` | `path`, `content`, `overwrite`\|`append` (existing file) | `Collision` | YES |
| `EDIT` | `edit_file` | `path`, `query` (AST, byte-exact element; `""` deletes) | `SyntaxGuard` | YES |
| `EDIT:SEC` | `edit_file` | `path`, `query`, `section=["Title","Tasks"]` (Markdown) | `SectionPaths` | YES |
| `ANCHOR` | `edit_file` | `path`, `anchor` (literal, exact-once, verbatim) | `Uniqueness` | YES |
| `PATCH` | `edit_file` | `path`, `grep` (Regex, single line) | `LineMatch` | YES |
| `CUT` | `edit_file` | `path`, `from_line`, `to_line` | `Range` | YES |
| `BATCH` | `edit_files` | `edits[]` (resolve-then-apply, atomic) | `Atomic` | YES |
| `TICK` | `toggle_checkbox` | `path`, `pattern`, `state`, `section=[..]` | `Uniqueness` | YES |
| `APPEND` | `append_to_section` | `path`, `section=["Title","Tasks"]\|"## Tasks"`, `content`, `position` (`end` = the section's own list, before subsections) | `SectionPaths` | YES |
| `RENAME` | `rename_symbol` | `path`, `old_name`, `new_name`, `scope=file\|directory\|project` | `SpanOnly` | YES |
| `OOPS` | `undo` | (none) | `Journal` | N/A |

## 3. HEURISTICS (AUTO-RESPONSE)
`EACCES` -> `PermissionFixer` (Chk `uid`, `mode`)
`ENOENT` -> `SiblingTyposHint` (Did you mean `config.toml`?)
`GIT_IGN` -> `GitAwareness` (WARN: Ignored file)
`SYNTAX` -> `SyntaxGuard` (WARN when broken: `syntax_errors: N`, `first_error_line`; once per write)
`SEP_DUP` -> `separator_trimming` (replacement ended with the `,`/`;` the file already has)
`INDENT` -> `indent_mismatch` (WARN: naked body left of the element it replaced; written as sent)
`SAME` -> `unchanged` (identical content: nothing written or journaled)
`NO_IGN` -> `agentignore_missing` (once: walk hit `target/`, lockfiles, no `.agentignore`)
`ANCHOR_WS` -> `whitespace_only: true` (anchor matches except indentation; copy `context_window`)

## 4. CRITICAL PATHS
1. **UNKNOWN_CTX**: `analyze_dir` -> `find_files` -> `read_file`
2. **DEBUG_BUG**: `read_syslogs` -> `search_text(error string)` -> `git_read(blame)` -> `trace_symbol`
3. **REFACTOR**: `read_file(query)` -> `trace_symbol` -> `edit_file(AST)` at each site -> `test`
4. **DOCS**: `read_file(section)` -> `toggle_checkbox(section)` / `append_to_section(section)`
5. **PANIC**: `undo` -> `read_file` (verify state)

## 5. AXIOMS
- **NO_GUESS**: `path` must exist OR you explain why creating.
- **NO_BLIND**: `read_file` before `edit_file`. Always.
- **NO_MAGIC**: `edit_file(grep)` changes ONE line. Use `query` for blocks.
- **NO_LINES**: address elements, sections, symbols, anchors — never byte offsets; lines are for reading.
- **SYMMETRIC**: write an element exactly as `read_file(query)` returned it.
