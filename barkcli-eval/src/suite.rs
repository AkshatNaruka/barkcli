//! Frozen RunRecord suite loader (blueprint P0.2).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};

/// One deterministic, replayable evaluation task derived from real git history.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrozenTask {
    pub id: String,
    pub title: String,
    pub language: String,
    pub repo: String,
    pub commit: String,
    #[serde(default)]
    pub changed_files: Vec<String>,
    pub oracle: String,
    #[serde(default)]
    pub base_pass_rate: f64,
    #[serde(default)]
    pub provenance: String,
}

impl FrozenTask {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() {
            bail!("frozen task has empty id");
        }
        if self.oracle.trim().is_empty() {
            bail!("frozen task {} has no oracle command", self.id);
        }
        if !(0.0..=1.0).contains(&self.base_pass_rate) {
            bail!("frozen task {} has invalid base_pass_rate", self.id);
        }
        Ok(())
    }
}

/// Locate the repository root that owns `benchmarks/frozen`.
pub fn benchmark_root() -> Result<PathBuf> {
    if let Ok(dir) = std::env::var("BARK_EVAL_ROOT") {
        return Ok(PathBuf::from(dir));
    }
    let mut dir = std::env::current_dir().context("cannot read current directory")?;
    loop {
        if dir.join("benchmarks").join("frozen").is_dir() {
            return Ok(dir);
        }
        if !dir.pop() {
            break;
        }
    }
    Ok(std::env::current_dir()?)
}

/// Load and validate every frozen fixture. Deterministic file order.
pub fn load_suite(root: &Path) -> Result<Vec<FrozenTask>> {
    let dir = root.join("benchmarks").join("frozen");
    if !dir.is_dir() {
        bail!("frozen suite directory not found: {}", dir.display());
    }
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            files.push(path);
        }
    }
    files.sort();
    let mut tasks = Vec::with_capacity(files.len());
    let mut seen = HashSet::new();
    for path in files {
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let task: FrozenTask = serde_json::from_str(&content)
            .with_context(|| format!("parsing {}", path.display()))?;
        task.validate()?;
        if !seen.insert(task.id.clone()) {
            return Err(anyhow!("duplicate frozen task id: {}", task.id));
        }
        tasks.push(task);
    }
    if tasks.is_empty() {
        bail!("no frozen tasks found in {}", dir.display());
    }
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frozen_suite_loads_with_expected_shape() {
        let root = benchmark_root().unwrap();
        let tasks = load_suite(&root).unwrap();
        assert!(tasks.len() >= 20, "expected at least 20 frozen tasks");
        assert!(tasks.iter().all(|task| task.oracle.contains("test")));
        assert!(tasks.iter().any(|task| task.language == "rust"));
        assert!(tasks.iter().any(|task| task.language == "typescript"));
        assert!(tasks.windows(2).all(|pair| pair[0].id < pair[1].id));
    }
}
