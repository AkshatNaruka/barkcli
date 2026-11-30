//! Snapshotted continual harness refinement (blueprint P6.2 / Loop 2 & 3).

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Immutable core prompts are never refinable; only supplemental harness
/// state under `.board/harness/` is.
pub const IMMUTABLE: &[&str] = &["CLAUDE.md", "AGENTS.md", "DESIGN.md"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessSnapshot {
    pub id: String,
    pub files: Vec<String>,
    pub content_hash: String,
}

/// Snapshot mutable harness files before a refinement pass so any change can
/// be rolled back instantly.
pub fn snapshot(root: &Path) -> Result<HarnessSnapshot> {
    let dir = root.join(".board").join("harness");
    let mut files = Vec::new();
    let mut hasher = Sha256::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        paths.sort();
        for path in paths {
            if !path.is_file() {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().to_string();
            if let Ok(bytes) = std::fs::read(&path) {
                hasher.update(&bytes);
                files.push(relative);
            }
        }
    }
    let content_hash = format!("{:x}", hasher.finalize());
    Ok(HarnessSnapshot {
        id: content_hash.chars().take(12).collect(),
        files,
        content_hash,
    })
}

/// A sleep-time skill candidate is never auto-activated: it must pass the
/// held-out suite and be hash-pinned by `barkcli skills lock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidate {
    pub name: String,
    pub source_run: String,
    pub hash: String,
    pub promoted: bool,
}

pub fn skill_candidate(name: &str, source_run: &str, body: &str) -> SkillCandidate {
    SkillCandidate {
        name: name.to_string(),
        source_run: source_run.to_string(),
        hash: format!("{:x}", Sha256::digest(body.as_bytes())),
        promoted: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_is_stable_and_immutable_files_are_declared() {
        let root = std::env::temp_dir().join(format!("bark_refine_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join(".board").join("harness");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("worker.md"), "supplemental prompt").unwrap();
        let a = snapshot(&root).unwrap();
        let b = snapshot(&root).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.files.len(), 1);
        assert!(IMMUTABLE.contains(&"CLAUDE.md"));
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn skill_candidates_start_unpromoted() {
        let candidate = skill_candidate("axum-route", "run-1", "SKILL body");
        assert!(!candidate.promoted);
        assert_eq!(candidate.hash.len(), 64);
    }
}
