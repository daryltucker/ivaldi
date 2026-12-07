//! Dependency lens: architecture graph via vecq::project_overview — the
//! canonical implementation shared with vecdb-server (vecq/src/project.rs:
//! "there is no duplication"). It performs its own walk per vecq's contract
//! (.vectorignore-aware), which is why it is the one lens outside the shared
//! collection.

use super::SliceCodebaseArgs;
use serde_json::{Value, json};
use vecq::{ProjectOverviewArgs, project_overview};

const MERMAID_CAP_BYTES: usize = 20_000;

pub async fn dependency(args: &SliceCodebaseArgs) -> Value {
    let overview = project_overview(ProjectOverviewArgs {
        path: args.path.clone(),
        max_depth: Some(args.depth),
        ignore_patterns: Vec::new(),
        respect_gitignore: false,
        bypass_vectorignore: false,
        skip_hidden: true,
    })
    .await;

    match overview {
        Ok(o) => {
            let mut mermaid = o.mermaid;
            let mut mermaid_truncated = false;
            if mermaid.len() > MERMAID_CAP_BYTES {
                let mut cut = MERMAID_CAP_BYTES;
                while !mermaid.is_char_boundary(cut) {
                    cut -= 1;
                }
                mermaid.truncate(cut);
                mermaid.push_str("\n%% [truncated]");
                mermaid_truncated = true;
            }
            json!({
                "available": true,
                "files_analyzed": o.files_analyzed,
                "files_skipped": o.files_skipped,
                "graph": o.graph,
                "mermaid": mermaid,
                "mermaid_truncated": mermaid_truncated,
                "entry_points": entry_points(&args.path),
            })
        }
        Err(e) => json!({ "available": false, "reason": e.to_string() }),
    }
}

/// Conventional entry points, from manifests present at the slice root.
fn entry_points(root: &std::path::Path) -> Vec<Value> {
    let mut points = Vec::new();
    if root.join("Cargo.toml").exists() {
        for candidate in ["src/main.rs", "src/lib.rs"] {
            if root.join(candidate).exists() {
                points.push(json!({ "manifest": "Cargo.toml", "entry": candidate }));
            }
        }
    }
    if root.join("package.json").exists() {
        let main = std::fs::read_to_string(root.join("package.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.get("main").and_then(|m| m.as_str()).map(String::from));
        points.push(json!({
            "manifest": "package.json",
            "entry": main.unwrap_or_else(|| "index.js".to_string()),
        }));
    }
    if root.join("go.mod").exists() && root.join("main.go").exists() {
        points.push(json!({ "manifest": "go.mod", "entry": "main.go" }));
    }
    if root.join("pyproject.toml").exists() {
        points.push(json!({ "manifest": "pyproject.toml", "entry": Value::Null }));
    }
    points
}
