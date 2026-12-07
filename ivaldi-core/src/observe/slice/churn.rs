//! Churn lens: git hotspots for the sliced path. Read-only `git log`, no
//! libgit dependency; absence of git or a repo degrades to an explained
//! null-lens, never a failure.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const MAX_COMMITS: usize = 500;

struct FileChurn {
    commits: usize,
    authors: std::collections::BTreeSet<String>,
    last_ts: i64,
}

/// Returns (hotspots_truncated, lens value).
pub fn churn(root: &Path, offset: usize, cap: usize) -> (bool, Value) {
    // \x01 separates commits, \x02 separates fields — content-safe.
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "log",
            &format!("--max-count={}", MAX_COMMITS),
            "--numstat",
            "--format=%x01%an%x02%at",
            "--",
            ".",
        ])
        .output();

    let output = match output {
        Ok(o) if o.status.success() => o,
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            return (
                false,
                json!({ "available": false, "reason": format!("git log failed: {}", err) }),
            );
        }
        Err(e) => {
            return (
                false,
                json!({ "available": false, "reason": format!("git unavailable: {}", e) }),
            );
        }
    };

    let text = String::from_utf8_lossy(&output.stdout);
    let mut per_file: BTreeMap<String, FileChurn> = BTreeMap::new();
    let mut commit_count = 0usize;

    for commit in text.split('\u{01}').filter(|c| !c.trim().is_empty()) {
        let mut lines = commit.lines();
        let Some(header) = lines.next() else { continue };
        let mut fields = header.split('\u{02}');
        let author = fields.next().unwrap_or("").to_string();
        let ts: i64 = fields
            .next()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        commit_count += 1;
        for line in lines {
            // numstat: "<added>\t<removed>\t<path>"
            let mut cols = line.split('\t');
            let (Some(_), Some(_), Some(path)) = (cols.next(), cols.next(), cols.next()) else {
                continue;
            };
            let entry = per_file.entry(path.to_string()).or_insert(FileChurn {
                commits: 0,
                authors: Default::default(),
                last_ts: 0,
            });
            entry.commits += 1;
            entry.authors.insert(author.clone());
            entry.last_ts = entry.last_ts.max(ts);
        }
    }

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let mut hotspots: Vec<(String, FileChurn)> = per_file.into_iter().collect();
    hotspots.sort_by_key(|entry| std::cmp::Reverse(entry.1.commits));

    let start = offset.min(hotspots.len());
    let mut page: Vec<(String, FileChurn)> = hotspots.into_iter().skip(start).collect();
    let default_cap = 20;
    let effective = if cap > 0 { cap } else { default_cap };
    let truncated = page.len() > effective;
    page.truncate(effective);

    let value = json!({
        "available": true,
        "commits_scanned": commit_count,
        "commits_cap": MAX_COMMITS,
        "hotspots": page.into_iter().map(|(file, c)| json!({
            "file": file,
            "commits": c.commits,
            "authors": c.authors.len(),
            "age_days": if c.last_ts > 0 { json!((now - c.last_ts).max(0) / 86_400) } else { Value::Null },
        })).collect::<Vec<Value>>(),
    });
    (truncated, value)
}
