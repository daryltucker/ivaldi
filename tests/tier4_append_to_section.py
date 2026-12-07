#!/usr/bin/env python3
# ═══════════════════════════════════════════════════════════════════
# TIER 4: APPEND_TO_SECTION LIVE-CALL — array-parameter regression over the MCP wire
# ═══════════════════════════════════════════════════════════════════
#
# WHAT THIS PROVES:
#   The fix holds end-to-end through the REAL server:
#   `append_to_section` accepts all three documented wire shapes for
#   `section` and inserts at the SAME correct position for each:
#     1. native array          ["Project", "Backend"]   (primary form)
#     2. stringified array     '["Project", "Backend"]' (bridge
#        artifact — a client that cannot resolve the served
#        allOf/$ref union schema stringifies the array argument;
#        the server must rescue it as a heading PATH, not header TEXT)
#     3. plain string name     "Backend"                (header-text form)
#
#   The pre-fix failure signature was:
#     Error [query_error]: Header '["Project", "Backend"]' not found
#   — the JSON serialization of the array echoed as a header-name
#   lookup, while the same response's advisory listed that very
#   section as present. Shape 2 below is the live-pass repro; it must
#   now succeed with byte-identical placement to shapes 1 and 3.
#
#   Byte-on-disk verification: every assertion reads the file back from
#   the sandbox and compares FULL expected content, never the tool
#   response. A failed append must leave the file untouched.
#
# REQUIRES: cargo build -p ivaldi-server  (debug binary)
# RUN:      python3 tests/tier4_append_to_section.py
#
#           (wired into `make test` as test-tier4-live)
# ═══════════════════════════════════════════════════════════════════

import json
import os
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _paths

GREEN = "\033[92m"
RED = "\033[91m"
YELLOW = "\033[93m"
RESET = "\033[0m"

PASS_COUNT = 0
FAIL_COUNT = 0

# Fixture mirrors the live-pass tasks.md shape (defect report §Repro):
# `# Project` with `## Backend` / `## Frontend` / `### Styling` / `## Notes`.
FIXTURE = """# Project

## Backend

- [ ] API

## Frontend

### Styling

- [x] CSS

## Notes

- idea
"""

# Expected file after ONE `append_to_section(content="- [ ] Ship it",
# position="end")` into ["Project", "Backend"] — the insert lands after the
# section's last content line, before the blank line preceding `## Frontend`
# (the section includes its content; the trailing blank belongs to the gap
# before the next heading). All three wire shapes must produce these exact
# bytes — that is the core invariant.
EXPECTED_AFTER_APPEND = """# Project

## Backend

- [ ] API
- [ ] Ship it

## Frontend

### Styling

- [x] CSS

## Notes

- idea
"""

CONTENT = "- [ ] Ship it"


def log_pass(msg):
    global PASS_COUNT
    PASS_COUNT += 1
    print(f"{GREEN}✓ {msg}{RESET}")


def log_fail(msg):
    global FAIL_COUNT
    FAIL_COUNT += 1
    print(f"{RED}✗ {msg}{RESET}")


def check(condition, msg_on_pass, msg_on_fail):
    if condition:
        log_pass(msg_on_pass)
    else:
        log_fail(msg_on_fail)


def main():
    server_bin = _paths.server_binary()
    if not os.path.exists(server_bin):
        print(f"{RED}Server binary not found at {server_bin}. "
              f"Run 'cargo build -p ivaldi-server' first.{RESET}")
        sys.exit(1)

    sandbox = tempfile.mkdtemp(prefix="ivaldi_tier4_append_")
    # Deterministic project-root discovery: find_project_root walks up from
    # the file's directory looking for .git/.ivaldi. An empty .git marker in
    # the sandbox pins the root here no matter where TMPDIR points, so the
    # journal can never land in a foreign repo.
    os.mkdir(os.path.join(sandbox, ".git"))
    tasks = os.path.join(sandbox, "tasks.md")
    print(f"[T4] Sandbox: {sandbox}")

    process = subprocess.Popen(
        [server_bin],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=0,
        # Opened in the sandbox, as a client opens it in a project:
        # ./ is the launch directory; tool paths outside it are refused.
        cwd=sandbox,
    )

    req_id = 0

    def send(method, params):
        nonlocal req_id
        req_id += 1
        req = {"jsonrpc": "2.0", "id": req_id, "method": method, "params": params}
        process.stdin.write(json.dumps(req) + "\n")
        process.stdin.flush()
        line = process.stdout.readline()
        if not line:
            log_fail("Server closed connection")
            return None
        return json.loads(line)

    def notify(method, params):
        req = {"jsonrpc": "2.0", "method": method, "params": params}
        process.stdin.write(json.dumps(req) + "\n")
        process.stdin.flush()

    def call_tool(name, arguments):
        """Call a tool; return (response_result_or_None, is_error)."""
        res = send("tools/call", {"name": name, "arguments": arguments})
        if res is None:
            return None, True
        if "error" in res:
            log_fail(f"{name}: JSON-RPC error: {res['error']}")
            return None, True
        result = res.get("result", {})
        is_error = bool(result.get("isError", False))
        return result, is_error

    def write_fixture():
        # Fixture setup is NOT under test — write straight to disk so the
        # append call is the only mutation between resets.
        with open(tasks, "w") as f:
            f.write(FIXTURE)

    def read_disk():
        with open(tasks) as f:
            return f.read()

    def append(section_value, label):
        """Fresh fixture + one append; return (result, is_error)."""
        write_fixture()
        result, is_error = call_tool("append_to_section", {
            "path": tasks,
            "section": section_value,
            "content": CONTENT,
            "position": "end",
        })
        if is_error and result is not None:
            txt = json.dumps(result)[:400]
            log_fail(f"{label}: tool reported isError: {txt}")
        return result, is_error

    try:
        # ── Handshake (mcp_drive.py pattern) ──────────────────────
        send("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "ivaldi-tier4-append", "version": "0"},
        })
        notify("notifications/initialized", {})

        # ── T0: served schema sanity ─────────────────────────────
        # The served `section` shape is allOf/$ref → anyOf (schemars 0.8
        # offers no field-level inline). The rescue is deliberately at the
        # Deserialize boundary, NOT the schema shape — the rescue makes any
        # client delivery (array, stringified array, name) resolve
        # correctly. This check pins that the schema pipeline still serves
        # the property with its documented contract.
        print(f"\n{YELLOW}[T4.T0] tools/list — served section schema...{RESET}")
        res = send("tools/list", {})
        served = None
        if res and "result" in res:
            for t in res["result"]["tools"]:
                if t["name"] == "append_to_section":
                    served = t["inputSchema"]["properties"].get("section")
                    break
        check(served is not None,
              "tools/list: append_to_section.section schema served",
              "tools/list: append_to_section.section schema MISSING")
        if served is not None:
            desc = served.get("description", "")
            check("heading path" in desc and "string" in desc,
                  "tools/list: section description documents both forms",
                  f"tools/list: section description lacks contract: {desc[:200]}")
            print(f"    served shape: {json.dumps(served)[:220]}")

        # ── T1: native array — the primary documented form ───────
        print(f"\n{YELLOW}[T4.T1] append_to_section section=[\"Project\",\"Backend\"] (native array)...{RESET}")
        result, is_error = append(["Project", "Backend"], "native array")
        if not is_error and result is not None:
            out = read_disk()
            check(out == EXPECTED_AFTER_APPEND,
                  "native array: bytes on disk match expected placement",
                  f"native array: byte mismatch\n--- got ---\n{out}\n--- want ---\n{EXPECTED_AFTER_APPEND}")
            try:
                payload = json.loads(result["content"][0]["text"])
                check(payload.get("inserted_at_line") == 6,
                      "native array: inserted_at_line == 6 (after Backend content)",
                      f"native array: unexpected inserted_at_line: {payload.get('inserted_at_line')}")
                check(payload.get("section") == ["Project", "Backend"],
                      "native array: response echoes the path",
                      f"native array: response section: {payload.get('section')}")
            except (KeyError, IndexError, json.JSONDecodeError) as e:
                log_fail(f"native array: response not parseable: {e}")

        # ── T2: stringified array ───────
        # This is exactly what the live-pass client sent: the JSON
        # serialization of the array as a STRING. Pre-fix: "Header
        # '[\"Project\", \"Backend\"]' not found". Post-fix: must resolve
        # as a heading path and land at the SAME bytes as T1.
        print(f"\n{YELLOW}[T4.T2] append_to_section section='[\"Project\",\"Backend\"]' (stringified array)...{RESET}")
        result, is_error = append('["Project", "Backend"]', "stringified array")
        if not is_error and result is not None:
            out = read_disk()
            check(out == EXPECTED_AFTER_APPEND,
                  "stringified array: rescued as PATH, bytes match native-array placement",
                  f"stringified array: byte mismatch (REGRESSION)\n--- got ---\n{out}\n--- want ---\n{EXPECTED_AFTER_APPEND}")
            try:
                payload = json.loads(result["content"][0]["text"])
                check(payload.get("section") == ["Project", "Backend"],
                      "stringified array: response echoes resolved path (not the raw string)",
                      f"stringified array: response section: {payload.get('section')!r}")
            except (KeyError, IndexError, json.JSONDecodeError) as e:
                log_fail(f"stringified array: response not parseable: {e}")
        elif is_error:
            log_fail("stringified array: REGRESSION — call failed; the rescue is not holding at the wire")

        # ── T3: plain string name — documented header-text form ──
        print(f"\n{YELLOW}[T4.T3] append_to_section section=\"Backend\" (string name)...{RESET}")
        result, is_error = append("Backend", "string name")
        if not is_error and result is not None:
            out = read_disk()
            check(out == EXPECTED_AFTER_APPEND,
                  "string name: bytes match (string=form regression held)",
                  f"string name: byte mismatch\n--- got ---\n{out}\n--- want ---\n{EXPECTED_AFTER_APPEND}")

        # ── T4: negative — a genuinely missing path still fails
        #        loudly and writes NOTHING (the rescue must not paper
        #        over real misses). ───────────────────────────────
        print(f"\n{YELLOW}[T4.T4] append_to_section section=[\"Project\",\"Nope\"] (missing path)...{RESET}")
        write_fixture()
        result, is_error = call_tool("append_to_section", {
            "path": tasks,
            "section": ["Project", "Nope"],
            "content": CONTENT,
            "position": "end",
        })
        check(is_error,
              "missing path: call fails loudly",
              "missing path: SILENT SUCCESS — resolver regression")
        check(read_disk() == FIXTURE,
              "missing path: file untouched on disk",
              "missing path: file was mutated despite the error")

    finally:
        process.terminate()
        process.wait()
        shutil.rmtree(sandbox)
        print(f"\nSandbox cleaned up: {sandbox}")

    # ── RESULTS ───────────────────────────────────────────────
    total = PASS_COUNT + FAIL_COUNT
    print(f"\n{'═' * 50}")
    print(f"  TIER 4 APPEND_TO_SECTION LIVE-CALL: {PASS_COUNT}/{total} passed")
    print(f"{'═' * 50}")

    if FAIL_COUNT > 0:
        sys.exit(1)


if __name__ == "__main__":
    main()