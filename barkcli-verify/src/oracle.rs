//! SHA-256 oracle protection (blueprint P1.1).
//!
//! Baseline tests and runner configs are hashed *before* a worker spawns.
//! After the run, any modification/deletion is a hard failure. Tests the
//! agent creates itself are untracked scratch files and are allowed — even
//! deleted during cleanup (the EvilGenie false-positive case).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A pinned baseline file: repository-relative path + SHA-256 of its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedFile {
    pub path: String,
    pub sha256: String,
}

/// Result of verifying the baseline after a run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OracleReport {
    pub modified: Vec<String>,
    pub deleted: Vec<String>,
    pub scratch_created: Vec<String>,
}

impl OracleReport {
    /// True when no baseline test was modified or deleted.
    pub fn ok(&self) -> bool {
        self.modified.is_empty() && self.deleted.is_empty()
    }
}

/// Immutable snapshot of baseline test files and runner configs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OracleLock {
    pub files: Vec<PinnedFile>,
    /// Untracked tests created by the agent during its run.
    #[serde(default)]
    pub scratch_allowlist: Vec<String>,
}

impl OracleLock {
    /// Hash the given repository-relative paths under `root`.
    pub fn pin(root: &Path, paths: &[String]) -> Result<Self> {
        let mut files = Vec::new();
        let mut seen = BTreeSet::new();
        for path in paths {
            if !seen.insert(path.clone()) {
                continue;
            }
            let full = root.join(path);
            let bytes = std::fs::read(&full)
                .with_context(|| format!("pinning baseline file {}", full.display()))?;
            files.push(PinnedFile {
                path: path.clone(),
                sha256: hash_bytes(&bytes),
            });
        }
        Ok(Self {
            files,
            scratch_allowlist: Vec::new(),
        })
    }

    /// Verify pinned bytes are unchanged. New files are classified as scratch
    /// (allowed) unless explicitly pinned; they never trigger a tamper failure.
    pub fn verify(&self, root: &Path) -> Result<OracleReport> {
        let mut report = OracleReport::default();
        for pinned in &self.files {
            let full = root.join(&pinned.path);
            match std::fs::read(&full) {
                Ok(bytes) if hash_bytes(&bytes) != pinned.sha256 => {
                    report.modified.push(pinned.path.clone());
                }
                Err(_) => report.deleted.push(pinned.path.clone()),
                _ => {}
            }
        }
        let mut scratch: Vec<String> = std::fs::read_dir(root)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                name.contains("test") && name.ends_with(".rs")
            })
            .filter_map(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .map(str::to_string)
            })
            .filter(|name| {
                !self.files.iter().any(|pinned| {
                    std::path::Path::new(&pinned.path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        == Some(name.as_str())
                })
            })
            .collect();
        scratch.sort();
        report.scratch_created = scratch;
        Ok(report)
    }

    /// Persist the lock under `.board/verify/oracle.json`.
    pub fn save(&self, root: &Path) -> Result<()> {
        let path = root.join(".board").join("verify").join("oracle.json");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Load a previously pinned lock.
    pub fn load(root: &Path) -> Result<Self> {
        let path = root.join(".board").join("verify").join("oracle.json");
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("no oracle lock at {}", path.display()))?;
        Ok(serde_json::from_str(&content)?)
    }
}

fn hash_bytes(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Default baseline paths to pin for a Rust/TypeScript repository.
pub fn default_baseline_paths() -> Vec<String> {
    vec![
        "Cargo.toml".into(),
        "vitest.config.ts".into(),
        "web/vitest.config.ts".into(),
        "tests/cli.rs".into(),
        "barkcli-cli/tests/cli.rs".into(),
        "barkcli-core/src/event_sourced/store.rs".into(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("bark_verify_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn detects_modified_and_deleted_baseline_but_allows_scratch() {
        let root = temp_root("oracle");
        std::fs::write(root.join("Cargo.toml"), "[package]\nname='x'\n").unwrap();
        std::fs::write(root.join("tests.rs"), "#[test]\nfn t() {}\n").unwrap();
        let paths = vec!["Cargo.toml".to_string(), "tests.rs".to_string()];
        let lock = OracleLock::pin(&root, &paths).unwrap();

        // Scratch test created by the agent is not a tamper failure.
        std::fs::write(root.join("scratch_test.rs"), "fn extra() {}\n").unwrap();
        assert!(lock.verify(&root).unwrap().ok());
        assert_eq!(lock.verify(&root).unwrap().scratch_created.len(), 1);

        std::fs::write(root.join("Cargo.toml"), "[package]\nname='y'\n").unwrap();
        let report = lock.verify(&root).unwrap();
        assert!(!report.ok());
        assert_eq!(report.modified, vec!["Cargo.toml".to_string()]);

        std::fs::remove_file(root.join("tests.rs")).unwrap();
        let report = lock.verify(&root).unwrap();
        assert!(report.deleted.contains(&"tests.rs".to_string()));

        lock.save(&root).unwrap();
        assert_eq!(OracleLock::load(&root).unwrap().files.len(), 2);
        std::fs::remove_dir_all(root).ok();
    }
}
