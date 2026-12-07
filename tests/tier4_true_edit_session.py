#!/usr/bin/env python3
# ═══════════════════════════════════════════════════════════════════
# TIER 4: TRUE TEST — the "simple update to a function" session
# ═══════════════════════════════════════════════════════════════════
#
# ORIGIN: agents were taking more than 20 turns to make a simple update
# to a function.
#
# This gate replays the failure classes recovered from real journals and
# OpenCode transcripts, over the real MCP wire, and fails on ANY retry:
#   A. Finding 1: an edit_files batch of THREE shrinking, line-addressed
#      edits to ONE file in ASCENDING order (the exact .xbindkeysrc case
#      that mangled the file under sequential apply and forced
#      undo + 3 hand-shifted retries). Must land byte-exact in ONE call.
#   B. The canonical function update via AST query — one call, no
#      duplicated code afterwards.
#   C. The same via literal anchor (Finding 2's missing capability) —
#      one call, byte-exact.
#   D. undo restores the pre-edit state.
#
# TURN BOUND: every mutation must succeed on its FIRST attempt. The
# duplication check is byte-level: target text appears exactly once.
#
# TIME BUDGET: < 60s
# ═══════════════════════════════════════════════════════════════════

import json
import os
import subprocess
import sys
import tempfile

GREEN = "\033[92m"
RED = "\033[91m"
YELLOW = "\033[93m"
RESET = "\033[0m"

FAILED = False


def log_pass(msg):
    print(f"{GREEN}✓ {msg}{RESET}")


def log_fail(msg):
    global FAILED
    FAILED = True
    print(f"{RED}✗ {msg}{RESET}")


XBINDKEYS_LIKE = """# header comment
# block one
#"YOUR COMMAND HERE"
#    c:199

# block two
#"YOUR COMMAND HERE"
#    c:200

# block three
#"YOUR COMMAND HERE"
#    c:201

# trailer
"""

# Replace each 2-line stub with a single comment line — ascending order,
# each edit shrinks the file: the line-number trap.
XBINDKEYS_EXPECTED = """# header comment
# block one
# USED BY i3 (199). Do not bind here.

# block two
# USED BY i3 (200). Do not bind here.

# block three
# USED BY i3 (201). Do not bind here.

# trailer
"""

RUST_SRC = """pub fn compute(x: u32) -> u32 {
    x + 1
}

pub fn helper(y: u32) -> u32 {
    y * 2
}
"""


def main():
    import _paths

    server_bin = _paths.server_binary()
    if not os.path.exists(server_bin):
        log_fail(f"Server binary not found at {server_bin}. Run 'cargo build' first.")
        sys.exit(1)

    sandbox = tempfile.mkdtemp(prefix="ivaldi_tier4_true_")
    print(f"[T4-TRUE] Sandbox: {sandbox}")

    xb = os.path.join(sandbox, "bindings.conf")
    rs = os.path.join(sandbox, "logic.rs")
    with open(xb, "w") as f:
        f.write(XBINDKEYS_LIKE)
    with open(rs, "w") as f:
        f.write(RUST_SRC)

    process = subprocess.Popen(
        [server_bin],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        text=True,
        bufsize=0,
        cwd=sandbox,
    )
    req_id = 0

    def rpc(method, params):
        nonlocal req_id
        req_id += 1
        process.stdin.write(
            json.dumps({"jsonrpc": "2.0", "id": req_id, "method": method, "params": params})
            + "\n"
        )
        process.stdin.flush()
        line = process.stdout.readline()
        return json.loads(line) if line else None

    def call(name, arguments):
        res = rpc("tools/call", {"name": name, "arguments": arguments})
        ok = bool(res) and res.get("result", {}).get("isError") is False
        return ok, res

    try:
        rpc("initialize", {})

        # ── A: Finding 1 replay — ascending shrinking batch, ONE call ──
        print(f"\n{YELLOW}[A] edit_files: 3 ascending line-addressed edits, one batch{RESET}")
        ok, res = call(
            "edit_files",
            {
                "edits": [
                    {"path": xb, "from_line": 3, "to_line": 4,
                     "replacement": "# USED BY i3 (199). Do not bind here."},
                    {"path": xb, "from_line": 7, "to_line": 8,
                     "replacement": "# USED BY i3 (200). Do not bind here."},
                    {"path": xb, "from_line": 11, "to_line": 12,
                     "replacement": "# USED BY i3 (201). Do not bind here."},
                ]
            },
        )
        if not ok:
            log_fail(f"batch refused/errored on first attempt: {res}")
        else:
            with open(xb) as f:
                got = f.read()
            if got == XBINDKEYS_EXPECTED:
                log_pass("batch landed byte-exact in one call (no line-number trap)")
            else:
                log_fail(f"batch mangled the file:\n{got}")

        # ── B: canonical function update via AST query ──
        print(f"\n{YELLOW}[B] edit_file: update compute() via AST query{RESET}")
        ok, res = call(
            "edit_file",
            {
                "path": rs,
                "query": '.functions[] | select(.name == "compute")',
                "replacement": "pub fn compute(x: u32) -> u32 {\n    x + 42\n}",
            },
        )
        with open(rs) as f:
            got = f.read()
        if not ok:
            log_fail(f"AST edit failed on first attempt: {res}")
        elif got.count("pub fn compute") == 1 and "x + 42" in got and "x + 1" not in got:
            log_pass("function updated once, no duplication")
        else:
            log_fail(f"duplicated or wrong content:\n{got}")

        # ── C: same class of update via literal anchor ──
        print(f"\n{YELLOW}[C] edit_file: update helper() via anchor{RESET}")
        ok, res = call(
            "edit_file",
            {
                "path": rs,
                "anchor": "pub fn helper(y: u32) -> u32 {\n    y * 2\n}",
                "replacement": "pub fn helper(y: u32) -> u32 {\n    y * 3\n}",
            },
        )
        with open(rs) as f:
            got = f.read()
        if not ok:
            log_fail(f"anchor edit failed on first attempt: {res}")
        elif got.count("pub fn helper") == 1 and "y * 3" in got:
            log_pass("anchor edit landed once, byte-checked")
        else:
            log_fail(f"anchor edit wrong:\n{got}")

        # ── D: undo restores ──
        print(f"\n{YELLOW}[D] undo restores the pre-anchor-edit state{RESET}")
        ok, res = call("undo", {})
        with open(rs) as f:
            got = f.read()
        if ok and "y * 2" in got and "x + 42" in got:
            log_pass("undo reverted exactly one operation")
        else:
            log_fail(f"undo wrong (ok={ok}):\n{got}")

    finally:
        try:
            process.stdin.close()
            process.wait(timeout=5)
        except Exception:
            process.kill()

    if FAILED:
        print(f"\n{RED}TIER 4 TRUE TEST FAILED{RESET}")
        sys.exit(1)
    print(f"\n{GREEN}TIER 4 TRUE TEST PASSED — the 20-turn class stays dead{RESET}")


if __name__ == "__main__":
    main()
