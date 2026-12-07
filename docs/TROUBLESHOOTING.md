# Troubleshooting Guide

This guide helps resolve common issues with `ivaldi-mcp`.

## Search Operations Timeout

### Problem
`search_code`, `search_text` or `trace_symbol` fails with "… timed out after 30 seconds", naming `IVALDI_SEARCH_TIMEOUT`.

### Cause
Complex queries across large codebases can exceed the default 30-second timeout, especially filters like `contains()` over many files.

### Solutions

#### 1. Increase the timeout
Set `IVALDI_SEARCH_TIMEOUT` (seconds) in the server's environment — in your MCP client's configuration, since that is what launches the server:

```json
"ivaldi": {
  "command": "/home/you/.cargo/bin/ivaldi-server",
  "env": { "IVALDI_SEARCH_TIMEOUT": "60" }
}
```

#### 2. Narrow the search
Point `path` at the directory or file you mean instead of the whole project:

```json
{ "path": "src/response", "query": ".functions[] | select(.name | contains(\"format\"))" }
{ "path": "src/main.rs", "query": ".functions[]" }
```

#### 3. Prefer cheap filters
```json
// Slow: every function in the project, then a substring test on each name
{ "path": ".", "query": ".functions[] | select(.name | contains(\"test\"))" }

// Fast: one directory, an exact name
{ "path": "src", "query": ".functions[] | select(.name == \"test_function\")" }
```

`category` + `name_pattern` (friendly mode) is usually cheaper than a hand-written `query`, and `find_files` first narrows a large tree.

## A client that gives up before the server answers

Some MCP clients abandon a call that takes longer than their own timeout. Keep `IVALDI_SEARCH_TIMEOUT` below the client's timeout, so the server answers with a timeout error instead of the client giving up:

```json
"env": { "IVALDI_SEARCH_TIMEOUT": "10" }
```

## Environment variables not reaching the server

Variables exported in your shell are not seen by a server your MCP client launches. Set them in the client's configuration for the server (`env` in Claude Desktop's `mcpServers`, `environment` in OpenCode's `mcp` block, `-e` for `claude mcp add`).

## Getting Help

1. Check the logs (they go to stderr): `IVALDI_LOG=debug ivaldi-server`
2. Check what the server answers, by hand:
   ```bash
   printf '%s\n' \
     '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"manual","version":"0"}}}' \
     '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
     | ivaldi-server 2>/dev/null | jq -r 'select(.id==2) | .result.tools[].name'
   ```
3. File an issue at https://github.com/daryltucker/ivaldi/issues with: OS, codebase size, the call you made, and the error.

## Edit refusals carry context (no re-read needed)
`query`, `grep` and `anchor` refusals (no match, or more than one) include ±5 numbered lines around the best candidate (±2 around each of the first 5 ambiguous matches, plus a count of the rest), capped by `IVALDI_MAX_CONTENT`. An `anchor` is an exact substring match, whitespace included — a single-line anchor may be part of a line. A miss that differs only in leading whitespace says so (`whitespace_only: true`). The ambiguity scan stops counting at 32 occurrences.

## Multi-edit atomicity
`edit_files` resolves every selector against the ORIGINAL buffer then applies descending. One bad selector → whole batch refused (the error names the failing edit 1-based — "Batch refused at edit #2" is the SECOND edit in `edits[]` — zero bytes written). Overlapping ranges → hard error. Each written file = one undoable op. CRLF files stay CRLF (replacement joins adopt file convention).

## Policy refusals
Cedar `forbid` → error code `policy_deny` with `{"policy":"cedar-denied"}` context, on every gate (file-mutating tools and `run_command`). Evaluation failure fails closed with the same code. `run_command`'s gate is `Action::"exec"`. See [`ACL.md`](./ACL.md).

## Server refuses to start: policy load failure
`ivaldi-server` exits non-zero at startup with `CRITICAL: Failed to initialize server state: Cedar policy set in '<dir>' failed to load ...` when a policy directory exists but its set will not load — the chain names the offending `.cedar` file. This is fail-closed at load by design: one malformed file must never silently disable the valid `forbid` rules beside it. Fix the named file (or remove it) and restart; with no policy directory at all the server starts with the documented permit-all default. Verify a policy set before relying on it: start the server, then make one call a `forbid` rule should deny and confirm `policy_deny` comes back.

## Client cache staleness after upgrading ivaldi-server

### Problem
After upgrading the server, calls that worked before fail with `invalid_arg` naming a field the client swears is valid — or the client sends a schema shape the server never served.

### Cause
MCP clients cache the `tools/list` schemas. A cached schema is stale the moment the binary changes: fields that were renamed, moved or removed are still sent, and Ivaldi's strict arguments refuse unknown keys by design (naming the tool, the key and the accepted keys; nothing runs). For example, a client can cache a top-level `edit_files.preview` that the served schema never had — `preview` is per-edit inside `edits[]`.

### Solution
Reconnect the MCP client after every `ivaldi-server` upgrade (restart the client, or reload its MCP server entry) so it re-fetches `tools/list`. To check what a binary actually serves — not what a client cached — ask it directly (the `tools/list` command under Getting Help above), or, from a clone of the repository, use the wire probe:

```bash
tests/tools/wire_probe.py --tool edit_files          # the installed build
tests/tools/wire_probe.py --bin /path/to/ivaldi-server --tool edit_files
```

It prints the served build identity (`serverInfo.version`) and, with `--tool NAME`, that tool's served description and inputSchema. Check schema claims against the served schema, never a client's cache.
