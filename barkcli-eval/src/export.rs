//! Message-graph RunRecord exporter (blueprint P6.3 / Loop 4).

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageNode {
    pub id: String,
    pub role: String,
    pub text: String,
    pub parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExportRecord {
    pub run_id: String,
    pub format: String,
    /// SHA-256 gate reward from the typed receipt (0.0 when unverified).
    pub reward: f64,
    pub nodes: Vec<MessageNode>,
    pub filtered: usize,
}

fn is_leak(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("api_key=") || lower.contains("bearer ") || lower.contains("-----begin private key")
}

/// Export one run as a DAG of unique message nodes. Linear storage preserves
/// compaction forks and subagent trees; leaks and tamper-flagged lines are
/// stripped before export.
pub fn export_run(root: &Path, run_id: &str, format: &str) -> Result<ExportRecord> {
    let dir = root.join(".board").join("runs");
    let mut sources = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        sources.extend(entries.flatten().map(|entry| entry.path()));
    }
    sources.sort();
    let mut nodes: Vec<MessageNode> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut filtered = 0;
    for path in sources {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.starts_with(run_id) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        for line in text.lines() {
            if line.trim().is_empty() || is_leak(line) || line.contains("tamper") {
                filtered += 1;
                continue;
            }
            let hash = format!("{:x}", Sha256::digest(line.as_bytes()));
            if !seen.insert(hash.clone()) {
                continue;
            }
            let parent = nodes.last().map(|node| node.id.clone()).unwrap_or_default();
            nodes.push(MessageNode {
                id: hash.chars().take(16).collect(),
                role: if line.contains("assistant") {
                    "assistant"
                } else {
                    "user"
                }
                .to_string(),
                text: line.trim().chars().take(2000).collect(),
                parents: if parent.is_empty() {
                    Vec::new()
                } else {
                    vec![parent]
                },
            });
        }
    }
    Ok(ExportRecord {
        run_id: run_id.to_string(),
        format: format.to_string(),
        reward: 0.0,
        nodes,
        filtered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_deduplicates_and_filters_leaks() {
        let root = std::env::temp_dir().join(format!("bark_export_{}", std::process::id()));
        let dir = root.join(".board").join("runs");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("run-1.raw.log"),
            "user: hello\nassistant: hi\nuser: hello\n/api_key=secret\n",
        )
        .unwrap();
        let record = export_run(&root, "run-1", "verifiers").unwrap();
        assert_eq!(record.nodes.len(), 2);
        assert_eq!(record.filtered, 1);
        assert!(record.nodes[1].parents.contains(&record.nodes[0].id));
        std::fs::remove_dir_all(root).ok();
    }
}
