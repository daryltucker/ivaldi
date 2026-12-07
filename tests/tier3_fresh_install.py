#!/usr/bin/env python3
import os
import sys
import json
import subprocess
import tempfile
import time
import shutil

# ANSI colors
GREEN = "\033[92m"
RED = "\033[91m"
RESET = "\033[0m"

def log_pass(msg):
    print(f"{GREEN}✓ {msg}{RESET}")

def log_fail(msg):
    print(f"{RED}✗ {msg}{RESET}")
    sys.exit(1)

def main():
    # 1. Setup Sandbox
    sandbox = tempfile.mkdtemp(prefix="ivaldi_tier3_")
    print(f"Running Tier 3 Test in Sandbox: {sandbox}")
    
    # Locate Binary (target dir may be redirected by .cargo/config.toml)
    import _paths
    server_bin = _paths.server_binary()

    if not os.path.exists(server_bin):
        log_fail(f"Server binary not found at {server_bin}. Run 'cargo build' first.")

    # 2. Start Server Process
    # Opened in the sandbox, as a client opens it in a project: ./ is the
    # launch directory and every tool path must stay inside it, so a server
    # started in the repo correctly refuses to write into a /tmp sandbox.
    process = subprocess.Popen(
        [server_bin],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=sys.stderr, # Pass stderr through to console for debugging
        text=True,
        bufsize=0, # Unbuffered
        cwd=sandbox,
    )

    def send_request(method, params, req_id):
        req = {
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        }
        json_str = json.dumps(req) + "\n"
        process.stdin.write(json_str)
        process.stdin.flush()
        
        # Read response
        line = process.stdout.readline()
        if not line:
            log_fail("Server closed connection unexpectedly")
        return json.loads(line)

    try:
        # 3. Initialize
        print("Initializing...")
        # Note: Ivaldi implementation might not strictly require initialize for tools, 
        # but let's assume we skip straight to tools/call for this simple test harness
        # or implement a minimal init if needed. Current ivaldi implementation handles tools/call directly.
        
        # 4. Scenario: Write -> Edit -> Undo
        test_file = os.path.join(sandbox, "test.txt")
        
        # Action A: Write File
        print("Testing: write_file...")
        res = send_request("tools/call", {
            "name": "write_file",
            "arguments": {
                "path": test_file,
                "content": "Hello World\n",
                "overwrite": True
            }
        }, 1)
        
        if "error" in res:
            log_fail(f"write_file failed: {res['error']}")
        
        if not os.path.exists(test_file):
            log_fail("File was not created on disk")
        
        with open(test_file, 'r') as f:
            if f.read() != "Hello World\n":
                log_fail("File content mismatch after write")
        log_pass("write_file successful")

        # Action B: Edit File
        print("Testing: edit_file...")
        res = send_request("tools/call", {
            "name": "edit_file",
            "arguments": {
                "path": test_file,
                "grep": "^Hello",
                "replacement": "Goodbye"
            }
        }, 2)

        # A tool refusal is result.isError, not a JSON-RPC error. This test
        # used to send a bogus `overwrite` here and pass because the server
        # dropped unknown arguments and the check below never looked.
        if "error" in res or res.get("result", {}).get("isError"):
            log_fail(f"edit_file failed: {res}")
            
        with open(test_file, 'r') as f:
            content = f.read()
            if "Goodbye" not in content:
                log_fail(f"Edit failed. Content: {content}")
        log_pass("edit_file successful")

        # Action C: Undo
        print("Testing: undo...")
        res = send_request("tools/call", {
            "name": "undo",
            "arguments": {
                
            }
        }, 3)

        if "error" in res:
            log_fail(f"undo failed: {res['error']}")
            
        with open(test_file, 'r') as f:
            content = f.read()
            if content != "Hello World\n":
                log_fail(f"Undo failed. Content: {content}")
        log_pass("undo successful")
        
    finally:
        # Cleanup
        process.terminate()
        process.wait()
        shutil.rmtree(sandbox)
        print("Sandbox cleaned up.")

if __name__ == "__main__":
    main()
