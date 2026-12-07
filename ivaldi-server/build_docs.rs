// Hand-written sections of docs/CONFIGURATION.md (that file is regenerated
// on every build, so its prose lives here). Included by build.rs.

const RUNTIME_ENV_DOCS: &str = r#"
## Environment only

| Environment Variable | Description | Default |
|----------------------|-------------|---------|
| `IVALDI_ROOT` | The ceiling every tool path must stay inside, relative or absolute (`:`-separated for several trees). The directory the server starts in must be inside it. | the project root (`./`) |
| `IVALDI_LOG` | Log level: `off`, `error`, `warn`, `info`, `debug`, `trace` (logs go to stderr). `RUST_LOG` is used when this is unset. | `info` |
| `IVALDI_MAX_CONTENT` | Upper bound, in bytes, on content a tool returns (file reads, search results, analyses); a call's own `limit` can only lower it. | no bound |
| `IVALDI_SEARCH_TIMEOUT` | Seconds before `search_code`, `search_text` or `trace_symbol` gives up. | `30` |
| `IVALDI_JOURNAL_KEEP` | Operations kept in the project journal; older lines, and the backups only they referenced, are pruned (by count, never by age). | `100` |
| `IVALDI_ADT_ENABLED` | Present (any value, even `false`) = record each tool operation in a vecdb collection. | off |
| `IVALDI_VECDB_URL` | The vecdb server those records go to. | `http://localhost:8080` |
| `IVALDI_ADT_COLLECTION` | The vecdb collection they go to. | `ivaldi_ops` |
"#;

const CONFIG_FILE_INTRO: &str = r#"
## Configuration file

Optional. Name it with `--config` / `IVALDI_CONFIG`; it is TOML, or JSON. A
file that does not exist is ignored; one that does not parse is reported in
the log and the defaults are used.

"#;

const CONFIG_FILE_EXAMPLE: &str = r#"
```toml
enable_gitignore = true

[safety]
isolation_mode = "Bubblewrap"   # or "None" (the default)
ro_bind_root = true             # run_command sees the filesystem read-only, except the project
network_isolation = true        # run_command has no network
```

`--exec-sandboxing fs,net` sets the same three `safety` values.
"#;

const STATE_DIR_DOCS: &str = r#"
## THE STATE DIRECTORY (`.ivaldi/`)

Every project ivaldi writes in gets one `.ivaldi/` at the project root (where
the client opened ivaldi, or the `project_root` it was given). It is private
(`0700`, files `0600`) and self-ignoring: ivaldi writes `.ivaldi/.gitignore`
containing `*`, so `git status` never shows it and the project's own
`.gitignore` is never edited.

| Path | What it is |
|------|------------|
| `journal.jsonl` | The event log: one JSONL line per tool call that wrote a file or ran a command — tool, selector, parameters, target path, checksums before/after, snapshot state. The newest `IVALDI_JOURNAL_KEEP` lines are kept. |
| `backups/<sha256>_<name>` | Pre-write copies backing `undo`, content-addressed, pruned with the journal. |
| `policies/*.cedar` | Cedar policies (see [`ACL.md`](./ACL.md)). Fails closed: a policy set that will not load refuses server startup, naming the offending file. |
| `session.toml` | Named sessions. |

**The snapshot gate.** A pre-write copy is taken only for a file git does
not ignore. For an ignored path (`.env`, `secrets/`, build output — the
places secrets and local state live) the write is still journaled, with every
string in its parameters replaced by `{bytes, sha256}` (`redacted: true`) and
`snapshot: {skipped: {reason: git_ignored}}`, but nothing is copied into
`backups/`; the response carries a `snapshot_skipped` advisory. `undo` on such
an entry consumes it and reports `restored: false, reason: not_snapshotted`
without touching the file. Without a repository nothing is ignored and
everything is snapshotted — the uncommitted project is the one that needs undo
most. A command (`run_command`) is an `exec` event with the command, its
arguments, the description and the exit code; it is never undoable.
"#;
