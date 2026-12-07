#!/usr/bin/env python3
"""Wire-level probe of an ivaldi-server binary: build identity, served tools,
and (optionally) one tool's served schema — before any behaviour claim.

Why this exists: two evaluations on the same day disagreed because one
talked to a stale installed binary and one to a fresh build. The first
line of any evaluation header is the `serverInfo.version` this prints
(`1.1.0` for a clean tagged build, else `1.1.0+<sha>[-dirty]`), and a
schema claim is checked against the served schema, not a client's cache.

Usage:
    tests/tools/wire_probe.py [--cwd DIR] [--bin PATH] [--tool NAME]

Defaults: cwd `.`, bin `~/.cargo/bin/ivaldi-server` (the installed build;
pass the target-dir binary to probe a fresh build).
"""

import argparse
import json
import subprocess
import sys
from pathlib import Path


def probe(binary: str, cwd: str) -> list[dict]:
    reqs = [
        {
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": {"name": "wire-probe", "version": "0"},
            },
        },
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}},
    ]
    payload = "".join(json.dumps(r) + "\n" for r in reqs).encode()
    proc = subprocess.run(
        [binary], input=payload, capture_output=True, cwd=cwd, timeout=30
    )
    if proc.returncode != 0 and not proc.stdout:
        sys.stderr.write(proc.stderr.decode(errors="replace"))
        sys.exit(f"ivaldi-server exited {proc.returncode} before answering")
    messages = []
    for line in proc.stdout.decode().splitlines():
        try:
            messages.append(json.loads(line))
        except json.JSONDecodeError:
            continue
    return messages


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--cwd", default=".")
    ap.add_argument("--bin", default=str(Path.home() / ".cargo/bin/ivaldi-server"))
    ap.add_argument("--tool", help="print this tool's served description and inputSchema")
    a = ap.parse_args()

    tools: list[dict] = []
    for msg in probe(a.bin, a.cwd):
        if msg.get("id") == 1:
            print("serverInfo:", json.dumps(msg["result"].get("serverInfo")))
        elif msg.get("id") == 2:
            tools = msg["result"]["tools"]
            names = sorted(t["name"] for t in tools)
            print(f"tools ({len(names)}):", " ".join(names))
    if a.tool:
        match = [t for t in tools if t["name"] == a.tool]
        if not match:
            sys.exit(f"tool {a.tool!r} is not served")
        print(json.dumps(match[0], indent=2))


if __name__ == "__main__":
    main()
