//! The served build can identify itself.
//!
//! Before this, `serverInfo.version` was the bare crate version for every
//! build, so a server built months before a fix and one built from the fix
//! were indistinguishable over the wire. build.rs now appends SemVer build
//! metadata `+<sha>[-dirty]` unless the build is a clean tagged commit.

use serde_json::json;

mod common;
use common::stdio::StdioTestServer;

#[test]
fn server_info_version_carries_build_identity() {
    let mut server = StdioTestServer::new();
    server.send(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {}
    }));
    let resp = server.recv();
    let version = resp["result"]["serverInfo"]["version"]
        .as_str()
        .unwrap_or_else(|| panic!("no serverInfo.version: {resp}"));

    let shape = regex::Regex::new(&format!(
        r"^{}(\+[0-9a-f]{{7}}(-dirty)?)?$",
        regex::escape(env!("CARGO_PKG_VERSION"))
    ))
    .unwrap();
    assert!(
        shape.is_match(version),
        "unexpected version shape: {version}"
    );
}
