#!/usr/bin/env python3
# ═══════════════════════════════════════════════════════════════════
# TIER 4: RENAME_SYMBOL LIVE-CALL — string-safety regression over the MCP wire
# ═══════════════════════════════════════════════════════════════════
#
# WHAT THIS PROVES:
#   The fix holds end-to-end through the REAL server: a
#   `rename_symbol` tools/call over stdio JSON-RPC rewrites code sites
#   but NEVER string-literal contents (or comment trivia). The Rust-side
#   regression suite (ivaldi-core/tests/rename_symbol_string_safety.rs)
#   pins the Mutator facade; this script pins the shipping MCP path.
#
#   Covers both AST-backed paths:
#     - Scalpel (symbol_type="function"): string inside the body survives
#     - Hammer  (scope="file"):           strings + top comment survive,
#                                         call sites renamed, word boundary
#                                         (helper_old) respected
#
#   Byte-on-disk verification: every assertion reads the file back from
#   the sandbox, never the tool response.
#
# REQUIRES: cargo build -p ivaldi-server  (debug binary)
# RUN:      python3 tests/tier4_rename_symbol.py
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

FIXTURE = '''// comment mentioning helper
pub fn helper(x: u32) -> u32 {
    let s = "helper in body string";
    println!("print helper");
    x + 1
}

pub fn helper_old(x: u32) -> u32 {
    x + 2
}

pub fn caller() -> u32 {
    let y = helper(1);
    let t = "helper mention";
    y + helper_old(2) + t.len() as u32
}
'''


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
    # Target dir may be redirected by .cargo/config.toml
    server_bin = _paths.server_binary()
    if not os.path.exists(server_bin):
        print(f"{RED}Server binary not found at {server_bin}. "
              f"Run 'cargo build -p ivaldi-server' first.{RESET}")
        sys.exit(1)

    sandbox = tempfile.mkdtemp(prefix="ivaldi_tier4_rename_")
    # Deterministic project-root discovery: find_project_root walks up from
    # the file's directory looking for .git/.ivaldi. An empty .git marker in
    # the sandbox pins the root here no matter where TMPDIR points, so the
    # journal can never land in a foreign repo.
    os.mkdir(os.path.join(sandbox, ".git"))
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
        """Call a tool; return the parsed response or None on transport failure."""
        res = send("tools/call", {"name": name, "arguments": arguments})
        if res is None:
            return None
        if "error" in res:
            log_fail(f"{name}: JSON-RPC error: {res['error']}")
            return None
        if '"isError":true' in json.dumps(res):
            log_fail(f"{name}: tool reported isError: {json.dumps(res)[:400]}")
            return None
        return res

    def write_fixture():
        return call_tool("write_file", {
            "path": os.path.join(sandbox, "lib.rs"),
            "content": FIXTURE,
            "overwrite": True,
        })

    def read_disk():
        with open(os.path.join(sandbox, "lib.rs")) as f:
            return f.read()

    try:
        # ── Handshake (mcp_drive.py pattern) ──────────────────────
        send("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "ivaldi-tier4-rename", "version": "0"},
        })
        notify("notifications/initialized", {})

        # ── SETUP: write the fixture through the wire ─────────────
        print(f"\n{YELLOW}[T4.R0] Writing fixture via write_file...{RESET}")
        if write_fixture() is None:
            print(f"{RED}Cannot continue without the fixture.{RESET}")
            sys.exit(1)
        check(read_disk() == FIXTURE,
              "write_file: fixture on disk byte-exact",
              "write_file: fixture mismatch on disk")

        # ── TEST 1: Scalpel — string inside the renamed span ──────
        print(f"\n{YELLOW}[T4.R1] rename_symbol (Scalpel: symbol_type=function)...{RESET}")
        res = call_tool("rename_symbol", {
            "path": os.path.join(sandbox, "lib.rs"),
            "old_name": "helper",
            "new_name": "helper_v2",
            "symbol_type": "function",
        })
        if res is not None:
            out = read_disk()
            check('"helper in body string"' in out,
                  "scalpel: string literal inside the span survived",
                  f"scalpel: CORRUPTED string literal\n{out}")
            check('"print helper"' in out,
                  "scalpel: macro string literal survived",
                  f"scalpel: CORRUPTED macro string\n{out}")
            check("pub fn helper_v2(x: u32) -> u32" in out,
                  "scalpel: definition renamed",
                  f"scalpel: definition not renamed\n{out}")
            check("pub fn helper_old(x: u32) -> u32" in out,
                  "scalpel: helper_old untouched (word boundary)",
                  f"scalpel: helper_old touched\n{out}")
            check("let y = helper_v2(1);" in out,
                  "default scope: call site in the same file renamed",
                  f"default scope: call site left behind\n{out}")

        # ── TEST 2: Hammer — whole-file masked replace ────────────
        print(f"\n{YELLOW}[T4.R2] rename_symbol (Hammer: scope=file)...{RESET}")
        write_fixture()
        res = call_tool("rename_symbol", {
            "path": os.path.join(sandbox, "lib.rs"),
            "old_name": "helper",
            "new_name": "helper_v2",
            "scope": "file",
        })
        if res is not None:
            out = read_disk()
            check('"helper in body string"' in out,
                  "hammer: body string survived",
                  f"hammer: CORRUPTED body string\n{out}")
            check('"print helper"' in out,
                  "hammer: macro string survived",
                  f"hammer: CORRUPTED macro string\n{out}")
            check('"helper mention"' in out,
                  "hammer: caller string survived",
                  f"hammer: CORRUPTED caller string\n{out}")
            check("// comment mentioning helper" in out,
                  "hammer: top-level comment (trivia) survived",
                  f"hammer: comment trivia rewritten\n{out}")
            check("pub fn helper_v2(x: u32) -> u32" in out,
                  "hammer: definition renamed",
                  f"hammer: definition not renamed\n{out}")
            check("let y = helper_v2(1);" in out,
                  "hammer: call site renamed",
                  f"hammer: call site not renamed\n{out}")
            check("pub fn helper_old(x: u32) -> u32" in out
                  and "helper_old(2)" in out,
                  "hammer: helper_old untouched everywhere (word boundary)",
                  f"hammer: helper_old touched\n{out}")
            check("helper_v2_old" not in out,
                  "hammer: no boundary leak (helper_v2_old absent)",
                  f"hammer: boundary leak\n{out}")

        # ── TEST 3: project scope across two files, then undo ────
        print(f"\n{YELLOW}[T4.R3] rename_symbol (scope=project, two files, undo x2)...{RESET}")
        write_fixture()
        other = os.path.join(sandbox, "other.rs")
        other_src = "use crate::lib::helper;\n\npub fn elsewhere() -> u32 {\n    helper(7)\n}\n"
        call_tool("write_file", {"path": other, "content": other_src, "overwrite": True})
        res = call_tool("rename_symbol", {
            "path": sandbox,
            "old_name": "helper",
            "new_name": "helper_v2",
            "scope": "project",
        })
        if res is not None:
            out = read_disk()
            with open(other) as f:
                other_out = f.read()
            check("pub fn helper_v2(x: u32) -> u32" in out and "let y = helper_v2(1);" in out,
                  "project: lib.rs definition and call renamed",
                  f"project: lib.rs not fully renamed\n{out}")
            check("use crate::lib::helper_v2;" in other_out and "helper_v2(7)" in other_out,
                  "project: other.rs import and call renamed",
                  f"project: other.rs not renamed\n{other_out}")
            check('"helper in body string"' in out,
                  "project: string literal survived",
                  f"project: CORRUPTED string literal\n{out}")
            inner = json.loads(res["result"]["content"][0]["text"])
            check(inner.get("files_modified") == 2 and inner.get("symbols_renamed") == 4,
                  "project: reports files_modified 2, symbols_renamed 4",
                  f"project: wrong counts: {inner}")
            call_tool("undo", {})
            call_tool("undo", {})
            with open(other) as f:
                other_back = f.read()
            check(read_disk() == FIXTURE and other_back == other_src,
                  "project: two undos restore both files byte-exact",
                  "project: undo did not restore both files")

        # ── TEST 4: a directory with scope=file is a refusal ──────
        print(f"\n{YELLOW}[T4.R4] rename_symbol (directory path, scope=file)...{RESET}")
        write_fixture()
        res = send("tools/call", {
            "name": "rename_symbol",
            "arguments": {
                "path": sandbox,
                "old_name": "helper",
                "new_name": "helper_v2",
                "scope": "file",
            },
        })
        text = json.dumps(res)
        check('"isError":true' in text.replace(" ", "") and "invalid_arg" in text,
              "directory + scope=file: invalid_arg refusal (no io_error)",
              f"directory + scope=file: wrong outcome: {text[:300]}")
        check(read_disk() == FIXTURE,
              "directory + scope=file: nothing written",
              "directory + scope=file: fixture changed")

    finally:
        process.terminate()
        process.wait()
        shutil.rmtree(sandbox)
        print(f"\nSandbox cleaned up: {sandbox}")

    # ── RESULTS ───────────────────────────────────────────────
    total = PASS_COUNT + FAIL_COUNT
    print(f"\n{'═' * 50}")
    print(f"  TIER 4 RENAME_SYMBOL LIVE-CALL: {PASS_COUNT}/{total} passed")
    print(f"{'═' * 50}")

    if FAIL_COUNT > 0:
        sys.exit(1)


if __name__ == "__main__":
    main()