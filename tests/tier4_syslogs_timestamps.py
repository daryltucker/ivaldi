#!/usr/bin/env python3
# ═══════════════════════════════════════════════════════════════════
# TIER 4: READ_SYSLOGS LIVE-CALL — timestamp regression over the MCP wire
# ═══════════════════════════════════════════════════════════════════
#
# WHAT THIS PROVES:
#   The fix holds end-to-end through the REAL server:
#   `read_syslogs` returns REAL RFC 3339 timestamps for journal
#   entries — never the pre-fix "unknown" on every entry.
#
#   Pre-fix failure signature: every entry's timestamp was
#   "unknown", even for service entries carrying a PID. Root cause
#   (systemd 262): `sd_journal_get_data`
#   returns -EINVAL for the `__`-prefixed native metadata field
#   `__REALTIME_TIMESTAMP` (same for `__MONOTONIC_TIMESTAMP`), while
#   every text field (_PID, PRIORITY, MESSAGE, …) reads fine; the old
#   code swallowed the error (`if let Ok(Some(..))`) and degraded to
#   "unknown". The fix reads the timestamp through the typed accessor
#   `sd_journal_get_realtime_usec` (crate `Journal::timestamp_usec`),
#   which returns correct CLOCK_REALTIME
#   microseconds for the positioned entry.
#
#   Checks:
#     T1  unfiltered recent read: every entry's timestamp is a real
#         RFC 3339 string (not "unknown"), parses, and falls within a
#         plausible range [2020-01-01, now + 1 day].
#     T2  service-filtered read (the original symptom case): take a
#         service name from T1's results, filter on it, and assert the
#         same per-entry timestamp invariants — including entries that
#         carry a PID.
#
#   Graceful skip: on hosts where the journal is not accessible the
#   tool returns a structured error before reading any entry; this
#   test then prints SKIP and exits 0 (same tolerance as the tier2
#   syslogs smoke test). Any error AFTER a successful read — notably
#   the new loud timestamp-read failure — is a FAIL, never a skip.
#
# REQUIRES: cargo build -p ivaldi-server  (debug binary) + an
#           accessible systemd journal for the strict path.
# RUN:      python3 tests/tier4_syslogs_timestamps.py
#
#           (wired into `make test` as test-tier4-live)
# ═══════════════════════════════════════════════════════════════════

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from datetime import datetime, timedelta, timezone

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import _paths

GREEN = "\033[92m"
RED = "\033[91m"
YELLOW = "\033[93m"
RESET = "\033[0m"

PASS_COUNT = 0
FAIL_COUNT = 0

# RFC 3339 date-time shape. chrono renders UTC as "+00:00", but accept
# "Z" too so the test pins the standard, not one renderer's choice.
RFC3339_RE = re.compile(
    r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d{1,9})?([+-]\d{2}:\d{2}|Z)$"
)

RANGE_EARLIEST = datetime(2020, 1, 1, tzinfo=timezone.utc)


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


def parse_rfc3339(ts):
    """Parse an RFC 3339 string into an aware datetime; None if unparseable."""
    try:
        return datetime.fromisoformat(ts.replace("Z", "+00:00"))
    except ValueError:
        return None


def assert_real_timestamps(logs, label):
    """Every entry must carry a real, parseable, in-range RFC 3339 timestamp.

    The invariant: no entry may be "unknown".
    Returns True when all entries pass.
    """
    ok = True
    for i, entry in enumerate(logs):
        ts = entry.get("timestamp")
        if ts == "unknown":
            log_fail(f"{label}[{i}]: timestamp is 'unknown' (REGRESSION)")
            ok = False
            continue
        if not isinstance(ts, str) or not RFC3339_RE.match(ts):
            log_fail(f"{label}[{i}]: timestamp is not RFC 3339: {ts!r}")
            ok = False
            continue
        dt = parse_rfc3339(ts)
        if dt is None:
            log_fail(f"{label}[{i}]: timestamp does not parse: {ts!r}")
            ok = False
            continue
        if dt.tzinfo is None:
            dt = dt.replace(tzinfo=timezone.utc)
        now = datetime.now(timezone.utc)
        if not (RANGE_EARLIEST <= dt <= now + timedelta(days=1)):
            log_fail(f"{label}[{i}]: timestamp out of plausible range: {ts!r}")
            ok = False
    if ok:
        log_pass(f"{label}: all {len(logs)} entries carry real RFC 3339 timestamps")
    return ok


def main():
    server_bin = _paths.server_binary()
    if not os.path.exists(server_bin):
        print(f"{RED}Server binary not found at {server_bin}. "
              f"Run 'cargo build -p ivaldi-server' first.{RESET}")
        sys.exit(1)

    sandbox = tempfile.mkdtemp(prefix="ivaldi_tier4_syslogs_")
    # Deterministic project-root discovery (tier4 pattern): an empty .git
    # marker pins the root to the sandbox so nothing lands in a foreign repo.
    os.mkdir(os.path.join(sandbox, ".git"))
    print(f"[T4] Sandbox: {sandbox}")

    process = subprocess.Popen(
        [server_bin],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=0,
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

    def content_text(result):
        try:
            return result["content"][0]["text"]
        except (KeyError, IndexError, TypeError):
            return json.dumps(result)[:400]

    try:
        # ── Handshake (tier4 pattern) ─────────────────────────────
        send("initialize", {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "ivaldi-tier4-syslogs", "version": "0"},
        })
        notify("notifications/initialized", {})

        # ── T1: unfiltered recent read — every timestamp real ─────
        print(f"\n{YELLOW}[T4.T1] read_syslogs limit=20 (unfiltered, recent)...{RESET}")
        result, is_error = call_tool("read_syslogs", {"limit": 20})
        if is_error:
            text = content_text(result) if result is not None else "<no result>"
            # The new loud timestamp-read failure must FAIL, never skip.
            if "timestamp" in text.lower():
                log_fail(f"T1: loud timestamp failure (regressed): {text[:300]}")
            else:
                # Pre-read environment failure (journal absent / not
                # permitted): same tolerance as the tier2 smoke test.
                print(f"{YELLOW}SKIP: journal not accessible on this host: {text[:200]}{RESET}")
                print("      (strict timestamp verification requires journal access)")
                sys.exit(0)
        else:
            try:
                payload = json.loads(content_text(result))
            except (json.JSONDecodeError, TypeError) as e:
                log_fail(f"T1: response not parseable: {e}")
                payload = None
            if payload is not None:
                logs = payload.get("logs", [])
                if not logs:
                    print(f"{YELLOW}SKIP: journal returned no entries — nothing to verify{RESET}")
                    sys.exit(0)
                print(f"    sample: {json.dumps(logs[0])[:220]}")
                assert_real_timestamps(logs, "T1")

                # ── T2: service-filtered read — the original symptom
                #       case (a service entry with a PID). ─────────
                service = next(
                    (e.get("service") for e in logs if e.get("service")), None
                )
                if service is None:
                    print(f"{YELLOW}[T4.T2] no entry carried a service name — "
                          f"filtered case vacuous here{RESET}")
                else:
                    print(f"\n{YELLOW}[T4.T2] read_syslogs service={service!r} limit=5...{RESET}")
                    result2, is_error2 = call_tool(
                        "read_syslogs", {"service": service, "limit": 5}
                    )
                    if is_error2 or result2 is None:
                        # T1 proved the journal readable; a filtered-read
                        # error now is a real defect, not an environment skip.
                        log_fail(f"T2: filtered read failed: "
                                 f"{content_text(result2)[:300] if result2 else '<no result>'}")
                    else:
                        try:
                            payload2 = json.loads(content_text(result2))
                            logs2 = payload2.get("logs", [])
                        except (json.JSONDecodeError, TypeError) as e:
                            log_fail(f"T2: response not parseable: {e}")
                            logs2 = []
                        check(len(logs2) > 0,
                              f"T2: service filter matched (≥1 entry for {service!r})",
                              "T2: service filter returned NO entries despite T1 seeing them")
                        check(all(e.get("service") == service for e in logs2),
                              "T2: every returned entry belongs to the filtered service",
                              "T2: filter leaked an entry from another service")
                        assert_real_timestamps(logs2, "T2")
                        with_pid = [e for e in logs2 if e.get("pid") is not None]
                        if with_pid:
                            print(f"    {len(with_pid)} entr(ies) carry a PID "
                                  f"(original symptom case) — e.g. ts={with_pid[0].get('timestamp')!r} "
                                  f"pid={with_pid[0].get('pid')}")
                        else:
                            print("    (no PID-carrying entries in this filtered window)")
    finally:
        process.terminate()
        process.wait()
        shutil.rmtree(sandbox)
        print(f"\nSandbox cleaned up: {sandbox}")

    # ── RESULTS ───────────────────────────────────────────────
    total = PASS_COUNT + FAIL_COUNT
    print(f"\n{'═' * 50}")
    print(f"  TIER 4 READ_SYSLOGS LIVE-CALL: {PASS_COUNT}/{total} passed")
    print(f"{'═' * 50}")

    if FAIL_COUNT > 0:
        sys.exit(1)


if __name__ == "__main__":
    main()