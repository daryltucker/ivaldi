use serde_json::json;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use tempfile::TempDir;

/// RAII Wrapper for Stdio Server Process
#[allow(dead_code)]
pub struct StdioTestServer {
    pub process: Child,
    pub stdin: Option<ChildStdin>, // Option to allow taking it
    pub reader: Option<BufReader<ChildStdout>>, // Buffered reader for stdout
    pub temp_dir: TempDir,
    pub root: std::path::PathBuf,
}

#[allow(dead_code)]
impl StdioTestServer {
    pub fn prepare() -> (TempDir, std::path::PathBuf) {
        let temp_dir = TempDir::new().expect("Failed to create temp dir");
        let root = temp_dir.path().join("project");
        fs::create_dir_all(&root).expect("Failed to create project root");
        // The binary is CARGO_BIN_EXE_ivaldi-server, built by the outer cargo
        // before integration tests run — never a spawned `cargo build`.
        (temp_dir, root)
    }

    pub fn spawn(temp_dir: TempDir, root: std::path::PathBuf) -> Self {
        Self::spawn_with_env(temp_dir, root, std::collections::HashMap::new())
    }

    pub fn spawn_with_env(
        temp_dir: TempDir,
        root: std::path::PathBuf,
        env: std::collections::HashMap<&str, &str>,
    ) -> Self {
        let server_bin = env!("CARGO_BIN_EXE_ivaldi-server");

        let mut cmd = Command::new(server_bin);
        cmd.current_dir(&root);
        cmd.env("IVALDI_CONFIG", temp_dir.path().join("config"));

        for (k, v) in env {
            cmd.env(k, v);
        }

        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("Failed to spawn server");

        let stdin = child.stdin.take().expect("Failed to open stdin");
        let stdout = child.stdout.take().expect("Failed to open stdout");
        let reader = BufReader::new(stdout);

        Self {
            process: child,
            stdin: Some(stdin),
            reader: Some(reader),
            temp_dir,
            root,
        }
    }

    pub fn new() -> Self {
        let (temp_dir, root) = Self::prepare();
        Self::spawn(temp_dir, root)
    }

    /// Send a JSON-RPC request
    pub fn send(&mut self, req: serde_json::Value) {
        let req_str = req.to_string();
        if let Some(stdin) = self.stdin.as_mut() {
            stdin
                .write_all(req_str.as_bytes())
                .expect("Failed to write to stdin");
            stdin
                .write_all(b"\n")
                .expect("Failed to write newline to stdin");
            stdin.flush().expect("Failed to flush stdin");
        } else {
            panic!("Stdin not available");
        }
    }

    /// Read a JSON-RPC response
    pub fn recv(&mut self) -> serde_json::Value {
        let mut line = String::new();
        if let Some(reader) = self.reader.as_mut() {
            let bytes = reader
                .read_line(&mut line)
                .expect("Failed to read line from stdout");
            if bytes == 0 {
                panic!("Server closed stdout unexpectedly");
            }
            serde_json::from_str(&line).expect("Failed to parse JSON response")
        } else {
            panic!("Stdout reader not available");
        }
    }

    /// Helper to initialize default session
    pub fn initialize(&mut self) {
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {}
        });
        self.send(init_req);
        let resp = self.recv();
        assert!(resp.get("error").is_none(), "Initialize failed: {:?}", resp);
    }
}

impl Drop for StdioTestServer {
    fn drop(&mut self) {
        // Graceful first: closing stdin ends the server's line loop, letting
        // it exit cleanly — required for llvm-cov profraw flushing (a
        // SIGKILLed instrumented process reports 0% coverage). Kill only as
        // a fallback.
        drop(self.stdin.take());
        for _ in 0..40 {
            if let Ok(Some(_)) = self.process.try_wait() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
