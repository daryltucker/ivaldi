# Ivaldi Advisory Catalog

This document tracks all formal advisory messages issued by Ivaldi. These messages are designed as **Transparent Instrumentation** to provide Agents with factual state telemetry.

## 1. Surgical Heuristics (Smart Surgery)

Triggered during `edit_file` operations to ensure structural integrity.

| ID | Level | Message | Rationale |
|----|-------|---------|-----------|
| `indentation_healing` | Info | "Surgical content was indented to match the target site's structural depth." | Applied to small edits (<100 lines) that are missing base whitespace but intended for an indented site. |
| `anchor_trimming_leading` | Info | "Leading anchor line detected and removed from replacement string." | Removes a redundant line from the start of the replacement if it matches the line immediately before the edit site. |
| `anchor_trimming_trailing` | Info | "Trailing anchor line detected and removed from replacement string." | Removes a redundant line from the end of the replacement if it matches the line immediately after the edit site. |
| `indentation_mismatch` (refusal) | Error (`invalid_arg`) | "Indentation mismatch: replacement has N spaces, target has M spaces. Write at indent 0 (tool shifts) or at exact target indent (M spaces)." | A `grep`/`from_line` edit whose replacement is indented, but not to the target site's depth, is refused and nothing is written: re-indenting it could only be a guess. |
| `grep_multi_line_replacement` | Info | "NOTE: Grep matched 1 line but replacement has multiple lines. Only the matched line was replaced. Use 'from_line'/'to_line' or an AST query to replace multi-line blocks." | Triggered when grep finds exactly 1 match but the replacement spans multiple lines. Guides the agent toward the correct selector. |
| `separator_trimming` | Info | "The replacement ended with the separator (`,`/`;`) that follows the element in the file; the duplicate was dropped." | `query` edits splice the element's bytes; a separator after it is trivia. A replacement copied with the separator would double it. |
| `edited` (site) | Info | `{"edited": "function m", "line_start": 5, "line_end": 7, "column_start": 5}` | Where a `query` edit (or toggle/append) landed, for the human; the agent never needs to send a position. |
| `missing_span` | Warn | `{"issue": "missing_span", "element", "query", "context_window"}` | vecq returned the element without a source span; the edit is refused rather than spliced by line (a parser contract violation). |

## 2. Investigative Heuristics (Crime Scene)

Triggered on operation failure to provide context for self-correction.

| ID | Level | Observation Type | Factual Data Provided |
|----|-------|------------------|-----------------------|
| `permission_fixer` | Warn | `EACCES` (Permission Denied) | UID/GID of process, target metadata, parent directory metadata (including ownership/modes). |
| `sibling_typos` | Info | `NotFound` (File Missing) | List of alternative matches in the same directory using Levenshtein distance. |
| no match (refusal context) | Suggest | Query failed to match | Available AST targets (functions/structs) or similar lines for grep patterns. An `anchor` miss carries `closest_line` + `context_window`, and `whitespace_only: true` when the anchor occurs exactly once if leading whitespace is ignored (matching itself stays exact). `file.file_type` is the file's real type for every selector. |
| ambiguous (refusal context) | Suggest | Query matched multiple | List of match locations (line numbers/signatures) to help with disambiguation. |

> These two arrive in the `advisory` array of the refusal (`query_error`) itself, at "Suggest" level; success-path advisories are only Info or Warn.

## 3. Environmental Heuristics

Triggered during pre/post-flight checks.

| ID | Level | Observation Type | Factual Data Provided |
|----|-------|------------------|-----------------------|
| `git_awareness` | Info | git ignores the target path | `git_status: ignored`, `path`. The same answer the snapshot gate uses: the write is journaled but not snapshotted. |
| `snapshot_skipped` | Warn | A write to a git-ignored path (or outside the project root) was journaled without a pre-write copy | `snapshot_skipped` (path), `reason`. Parameters in the journal entry are hashed; `undo` cannot restore this file. |
| `undo_not_restored` | Warn | `undo` consumed an entry it could not restore | `undo_not_restored` (path), `reason`: `not_snapshotted` (git-ignored, no copy kept, file left as it is) or `outside_project`. The next `undo` steps to the operation before it. |
| `syntax_guard` | Info (clean) / **Warn** (broken) | Syntax after a write — once per write, never on a read | `syntax_valid`, `syntax_errors` (vecq's count of ERROR/MISSING nodes), `first_error_line`; Python (whose parser refuses instead of counting) reports `first_error_line` and the refusal message, no count. `true` means zero syntax errors, not merely "it parsed". The write is not rolled back. |
| `indent_mismatch` | Warn | A `query` edit of a nested element whose replacement's continuation lines sit left of the element they replaced (a "naked" body) | `indent_mismatch` (the element), `expected_min_indent`, `found_min_indent`. The edit is written exactly as sent — this is a report, never a correction. The symmetric write-back (`read_file --query` output) never triggers it. |
| `unchanged` | Info | `write_file`/`edit_file` content identical to the file | `{"unchanged": true}` — nothing written, backed up or journaled, so the next `undo` still reverts the last real change. |
| `ownership_changed` | Warn | Atomic write of a file owned by another user/group that could not be handed back | `ownership_changed` (path), `was` (`uid:gid`). Permissions are always kept; writes go through symlinks to the real file. |
| `hard_links_detached` | Warn | Atomic write of a file with other hard links | `hard_links_detached` (path), `links`. The other names keep the previous content. |
| `agentignore_missing` | Info | A directory walk (`search_text`, `search_code`, `trace_symbol`) went through build output, dependencies or lockfiles and no `.agentignore` applies (none at or above the root, no `~/.agentignore`) | `agentignore_missing` (project root), `seen` (up to five, e.g. `target/`, `Cargo.lock`). Once per project per server run. |
| zero matches under `.agentignore` | Info | A directory walk with `respect_agentignore: true` found nothing while a `.agentignore` applies | States that excluded files were not searched and that `respect_agentignore: false` includes them. |
| `empty_with_filters` (`read_syslogs`, `git_read` log) | Info | An empty result while narrowing filters were supplied (syslogs: service/level/pattern/since/boot; git log: pathspec/since) | Names the filters that matched nothing and why each is suspect (e.g. the unit name may not exist on this host — `systemctl list-units` lists them). "Your filter matched nothing" becomes distinguishable from "nothing exists"; an unfiltered empty stays quiet. |
| `calls` (read_file --query) | Info | `{"calls": [{"element": "function beta", "calls": ["alpha"]}]}` | Symbols the returned elements call, so the agent can `trace_symbol` the next hop without a second read. |
| read truncation | Warn | `read_file` of a file over 1000 lines with no range, `query` or `section` | The first 500 and last 500 lines are returned; the advisory names the line count and `from_line`/`to_line`, `query` and `section` as the ways to read the rest. `force: true` reads it whole. |
| `ui_diff` (agent advisory ref) | Info | Agent copy of the edit diff, heuristic-gated (present only when ivaldi altered what the agent didn't author) | User/UI copy unconditional via MCP `annotations.audience: ["user"]`; `session_update diffs: always\|heuristic\|never` overrides agent copy; capped 80 lines + `IVALDI_MAX_CONTENT`. |
| `policy_deny` (`cedar-denied`) | Error | `Refused by policy: action 'X' on 'P' is forbidden` (file tools) / `Refused by policy: execution of command 'C' is restricted by security policy` (`run_command`) + `{"policy":"cedar-denied"}` | `forbid` match or fail-closed evaluation error on mutating tools / `Action::"exec"`. One code on every gate; a tool-warn advisory names the rule source. |
| `run_command_visibility` | Info | User-audience `$ <cmd> <args> — <description>` line | Every `run_command` should supply `description`; shown to the user; how it is displayed depends on the client. |

## 4. Usage Guidelines for Developers

When adding a new Advisory:
1.  **Add to this catalog**: Ensure it is documented with a neutral rationale.
2.  **Use Factual Language**: State what was observed and what the tool did.
3.  **Avoid Opinion**: Never tell the agent what they *should* do.
4.  **Tag with Tool ID**: Ensure the heuristic ID is included in the telemetry.
