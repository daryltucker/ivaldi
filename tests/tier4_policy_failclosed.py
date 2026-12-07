#!/usr/bin/env python3
# ═══════════════════════════════════════════════════════════════════
# TIER 4: POLICY FAIL-CLOSED FAULT INJECTION over the real server
# ═══════════════════════════════════════════════════════════════════
#
# WHAT THIS PROVES:
#   The Cedar policy gate fails CLOSED at LOAD time, not just at
#   evaluation time.
#
#   Pre-fix failure signature:
#   `ServerState::new` fell back to `PolicyEngine::permissive()` on any
#   load error, so ONE malformed .cedar file silently disabled the
#   ENTIRE policy set — valid `forbid` rules included — and every
#   mutating tool was permitted. The only signal was a tracing log
#   line the agent never sees.
#
#   The fix: a policy directory that EXISTS but whose set will not
#   load makes `ServerState::new` propagate the error; the server
#   refuses to start (non-zero exit) with the offending file named in
#   the error chain. "No policy directory → permit-all" is the
#   documented default and must keep working.
#
#   Checks (three isolated roots, each with an empty .git marker so
#   `./` pins the root and nothing lands in a foreign repo;
#   XDG_CONFIG_HOME is repointed at an empty dir so a global policy
#   directory on the host can never leak into any scenario):
#     A  valid deny.cedar (forbids write_file) + garbage broken.cedar
#        → startup REFUSED: non-zero exit, stderr names the policy
#        directory AND the broken file, and no write is served.
#        (This is the red case: pre-fix the server started and the
#        write SUCCEEDED.)
#     B  same root minus the garbage file → server starts and the
#        denied call returns isError with code `policy_deny` and
#        context {"policy":"cedar-denied"}; the target file on disk
#        is untouched. (Control: the deny set works when it loads —
#        true pre-fix too.)
#     C  no policy directory at all → server starts and write_file
#        succeeds (the documented permit-all default is intact).
#
# REQUIRES: cargo build -p ivaldi-server  (debug binary)
# RUN:      python3 tests/tier4_policy_failclosed.py
#           (wired into `make test` as test-tier4-policy)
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

DENY_POLICY = 'forbid(principal, action == Action::"write_file", resource);\n'
BROKEN_POLICY = "this is not @# cedar ] [ } {{\n"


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


def isolated_env(empty_home: str) -> dict:
    """A deterministic server environment: no host policy dir can be
    picked up through XDG_CONFIG_HOME, no IVALDI_ROOT ceiling from the
    caller's shell, and a fixed log level so the stderr assertions on
    scenario A do not depend on the operator's shell."""
    env = dict(os.environ)
    env["XDG_CONFIG_HOME"] = empty_home
    env.pop("IVALDI_ROOT", None)
    env["IVALDI_LOG"] = "info"
    return env


def make_root(with_policies: bool, with_broken: bool) -> tuple:
    """One isolated server root. Returns (root_dir, policy_dir_or_None)."""
    root = tempfile.mkdtemp(prefix="ivaldi_tier4_policy_")
    # Deterministic project-root discovery (tier4 pattern): an empty .git
    # marker pins the root to the sandbox.
    os.mkdir(os.path.join(root, ".git"))
    policy_dir = None
    if with_policies:
        policy_dir = os.path.join(root, ".ivaldi", "policies")
        os.makedirs(policy_dir)
        with open(os.path.join(policy_dir, "deny.cedar"), "w") as f:
            f.write(DENY_POLICY)
        if with_broken:
            with open(os.path.join(policy_dir, "broken.cedar"), "w") as f:
                f.write(BROKEN_POLICY)
    with open(os.path.join(root, "target.txt"), "w") as f:
        f.write("exists\n")
    return root, policy_dir


def rpc_payload(requests: list) -> bytes:
    return "".join(json.dumps(r) + "\n" for r in requests).encode()


def scenario_a(env_home: str, server_bin: str):
    """Malformed sibling next to a valid deny set → startup refused."""
    print(f"\n{YELLOW}[T4.A] valid deny.cedar + garbage broken.cedar "
          f"→ startup must be refused{RESET}")
    root, policy_dir = make_root(with_policies=True, with_broken=True)
    reqs = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2024-11-05", "capabilities": {},
                    "clientInfo": {"name": "tier4-policy-failclosed", "version": "0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
         "params": {"name": "write_file",
                    "arguments": {"path": "target.txt", "content": "x\n",
                                  "overwrite": True}}},
    ]
    try:
        proc = subprocess.run(
            [server_bin], input=rpc_payload(reqs), capture_output=True,
            cwd=root, env=isolated_env(env_home), timeout=60,
        )
        stderr = proc.stderr.decode(errors="replace")
        stdout = proc.stdout.decode(errors="replace")
        check(proc.returncode != 0,
              f"A: server refused to start (exit {proc.returncode})",
              "A: REGRESSION — server STARTED with an unloadable policy set "
              "(fail-open); exit was 0")
        check("broken.cedar" in stderr,
              "A: stderr names the offending file (broken.cedar)",
              f"A: stderr does not name the broken file: {stderr[-400:]!r}")
        check(".ivaldi/policies" in stderr or policy_dir in stderr,
              "A: stderr names the policy directory",
              f"A: stderr does not name the policy directory: {stderr[-400:]!r}")
        # No served write: pre-fix the server processed the call and the
        # write landed. Either signal (served result, or mutated file) is
        # the fail-open signature.
        served_write = any(
            '"id": 2' in line or '"id":2' in line
            for line in stdout.splitlines()
        )
        check(not served_write,
              "A: no write_file response was served",
              "A: the server served a write_file response before dying")
        with open(os.path.join(root, "target.txt")) as f:
            untouched = f.read() == "exists\n"
        check(untouched,
              "A: target.txt untouched on disk",
              "A: REGRESSION — write_file SUCCEEDED against a forbid policy "
              "(the fail-open signature)")
    finally:
        shutil.rmtree(root, ignore_errors=True)


def start_server(root: str, env_home: str, server_bin: str):
    """Start a server on an isolated root; returns the Popen or None."""
    return subprocess.Popen(
        [server_bin],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=0,
        cwd=root,
        env=isolated_env(env_home),
    )


def drive(process, requests: list) -> dict:
    """Send requests, collect responses by id. Returns {id: message}."""
    process.stdin.write("".join(json.dumps(r) + "\n" for r in requests))
    process.stdin.flush()
    responses = {}
    wanted = {r["id"] for r in requests if "id" in r}
    # The server answers in order; read until every wanted id arrived.
    while wanted:
        line = process.stdout.readline()
        if not line:
            break
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if msg.get("id") in wanted:
            responses[msg["id"]] = msg
            wanted.discard(msg["id"])
    return responses


INIT = {"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "tier4-policy-failclosed", "version": "0"}}}
NOTIF = {"jsonrpc": "2.0", "method": "notifications/initialized"}
WRITE_CALL = {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
              "params": {"name": "write_file",
                         "arguments": {"path": "target.txt", "content": "x\n",
                                       "overwrite": True}}}


def scenario_b(env_home: str, server_bin: str):
    """Valid deny set only → server starts, the denied call is denied."""
    print(f"\n{YELLOW}[T4.B] valid deny.cedar only → starts, write_file denied{RESET}")
    root, _ = make_root(with_policies=True, with_broken=False)
    process = start_server(root, env_home, server_bin)
    try:
        responses = drive(process, [INIT, NOTIF, WRITE_CALL])
        init = responses.get(1)
        check(init is not None,
              "B: server initialized (policy set loaded)",
              "B: server did not answer initialize — did it refuse to start "
              "over a VALID policy set?")
        res = responses.get(2, {}).get("result", {})
        is_error = bool(res.get("isError", False))
        check(is_error,
              "B: write_file refused by policy",
              "B: write_file SUCCEEDED against a valid forbid policy "
              "(fail-open at evaluation time)")
        err = res.get("error", {})
        check(err.get("code") == "policy_deny",
              f"B: error code is policy_deny ({err.get('code')})",
              f"B: error code is not policy_deny: {err!r}")
        check(err.get("context") == {"policy": "cedar-denied"},
              "B: error context carries {\"policy\":\"cedar-denied\"}",
              f"B: error context missing/wrong: {err.get('context')!r}")
        with open(os.path.join(root, "target.txt")) as f:
            untouched = f.read() == "exists\n"
        check(untouched,
              "B: target.txt untouched on disk",
              "B: target.txt was written despite the denial")
    finally:
        process.terminate()
        process.wait(timeout=10)
        shutil.rmtree(root, ignore_errors=True)


def scenario_c(env_home: str, server_bin: str):
    """No policy directory → permit-all default intact."""
    print(f"\n{YELLOW}[T4.C] no policy directory → starts, write_file allowed{RESET}")
    root, _ = make_root(with_policies=False, with_broken=False)
    process = start_server(root, env_home, server_bin)
    try:
        responses = drive(process, [INIT, NOTIF, WRITE_CALL])
        init = responses.get(1)
        check(init is not None,
              "C: server initialized (no policy dir → permit-all default)",
              "C: server did not initialize with no policy directory — "
              "the documented default regressed")
        res = responses.get(2, {}).get("result", {})
        is_error = bool(res.get("isError", False))
        check(not is_error,
              "C: write_file allowed (default permit-all intact)",
              f"C: write_file was refused with no policy dir: "
              f"{res.get('error')!r}")
        with open(os.path.join(root, "target.txt")) as f:
            written = f.read() == "x\n"
        check(written,
              "C: target.txt written on disk",
              "C: target.txt was not written despite the allow verdict")
    finally:
        process.terminate()
        process.wait(timeout=10)
        shutil.rmtree(root, ignore_errors=True)


def main():
    server_bin = _paths.server_binary()
    if not os.path.exists(server_bin):
        print(f"{RED}Server binary not found at {server_bin}. "
              f"Run 'cargo build -p ivaldi-server' first.{RESET}")
        sys.exit(1)

    env_home = tempfile.mkdtemp(prefix="ivaldi_tier4_policy_home_")
    print(f"[T4] Policy fail-closed fault injection; isolated XDG home: {env_home}")
    try:
        scenario_a(env_home, server_bin)
        scenario_b(env_home, server_bin)
        scenario_c(env_home, server_bin)
    finally:
        shutil.rmtree(env_home, ignore_errors=True)

    # ── RESULTS ───────────────────────────────────────────────
    total = PASS_COUNT + FAIL_COUNT
    print(f"\n{'═' * 50}")
    print(f"  TIER 4 POLICY FAIL-CLOSED: {PASS_COUNT}/{total} passed")
    print(f"{'═' * 50}")

    if FAIL_COUNT > 0:
        sys.exit(1)


if __name__ == "__main__":
    main()