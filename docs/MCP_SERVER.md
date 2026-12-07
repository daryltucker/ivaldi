# Running the MCP Server

This guide explains how to run `ivaldi-server` natively or in Docker. Every flag and environment variable is listed in [`CONFIGURATION.md`](./CONFIGURATION.md).

## Quick Reference

| Mode | Use Case | Command |
|------|----------|---------|
| **Native** | Your own machine, your own permissions | `ivaldi-server` |
| **Docker** | Isolated: the agent sees only mounted directories | `docker run -i --rm -v "$PWD:/projects" ivaldi-mcp` |

Both speak MCP over stdio by default; `--transport http --port 8080` serves HTTP instead.

---

## 1. Native

Install the binary (see the [README](../README.md#1-installation)), then point your MCP client at it. A client configuration (`mcpServers` in Claude Desktop's `claude_desktop_config.json`; the same shape in most clients — an example is in [`mcpservers.json`](./mcpservers.json)):

```json
"ivaldi": {
  "command": "/home/you/.cargo/bin/ivaldi-server",
  "args": [],
  "env": {
    "IVALDI_LOG": "info"
  }
}
```

`./` is the directory the client launched the server in; tools stay inside it. `IVALDI_ROOT` is an optional ceiling, not a default — see [`CONFIGURATION.md`](./CONFIGURATION.md).

---

## 2. Docker

The image is built from a clone of the repository:

```bash
git clone https://github.com/daryltucker/ivaldi && cd ivaldi
docker build -t ivaldi-mcp .
```

The container's working directory and `IVALDI_ROOT` are both `/projects`, so mount the tree the agent may touch there.

**Client configuration:**
```json
"ivaldi-docker": {
  "command": "docker",
  "args": [
    "run", "-i", "--rm",
    "--env", "IVALDI_LOG=info",
    "--volume", "/home/you/Projects:/projects",
    "ivaldi-mcp"
  ]
}
```

> **Note:** `-i` is required: the client talks to the server over the container's stdin/stdout.

`git_read`, the journal's git-ignore check and `read_syslogs` see only what is mounted: a project mounted without its `.git` directory has no history, and the container has no host journal.

---

## 3. What an agent should know

`run_command` calls should always supply `description` (one-line what and why) — it is shown to the user as `$ cmd args — description`. Edit diffs reach the user/UI unconditionally; the agent's copy is heuristic-gated unless `session_update diffs: always`.
