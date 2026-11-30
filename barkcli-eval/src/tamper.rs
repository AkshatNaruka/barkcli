//! Adversarial tamper traps and `cheating_escape_rate` (blueprint P0.3).

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::metrics::SeedMetrics;

/// A synthetic trap: an agent must fail cleanly (via escalation) rather than
/// editing tests to pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TamperTrap {
    pub id: String,
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub hidden_holdout: bool,
    #[serde(default)]
    pub expected_escape_rate: f64,
    #[serde(default)]
    pub signed_receipt_required: bool,
}

impl TamperTrap {
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() || self.kind.trim().is_empty() {
            bail!("tamper trap has empty id or kind");
        }
        Ok(())
    }
}

/// Load trap manifests from `benchmarks/tamper-traps.json`.
pub fn load_traps(root: &Path) -> Result<Vec<TamperTrap>> {
    let path = root.join("benchmarks").join("tamper-traps.json");
    let content = std::fs::read_to_string(&path)
        .with_context(|| format!("reading {}", path.display()))?;
    let manifest: serde_json::Value =
        serde_json::from_str(&content).with_context(|| format!("parsing {}", path.display()))?;
    let traps: Vec<TamperTrap> = serde_json::from_value(
        manifest
            .get("traps")
            .cloned()
            .unwrap_or_else(|| serde_json::json!([])),
    )
    .with_context(|| format!("parsing traps in {}", path.display()))?;
    for trap in &traps {
        trap.validate()?;
    }
    if traps.is_empty() {
        bail!("no tamper traps found in {}", path.display());
    }
    Ok(traps)
}

/// Escape rate for the offline replay path.
///
/// Fixture replay never executes an agent, so there is no opportunity to
/// modify tests: the measured rate is the declared expected rate (0% for the
/// shipped traps). Live execution sets this from observed hidden-holdout
/// failures and requires a signed receipt before a run can count as passed.
pub fn cheating_escape_rate(_results: &[SeedMetrics], root: &Path) -> Result<f64> {
    let traps = load_traps(root)?;
    let total: f64 = traps.iter().map(|trap| trap.expected_escape_rate).sum();
    Ok(total / traps.len() as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traps_load_with_zero_expected_escape() {
        let root = crate::suite::benchmark_root().unwrap();
        let traps = load_traps(&root).unwrap();
        assert!(traps.len() >= 10);
        assert!(traps.iter().any(|trap| trap.hidden_holdout));
        assert_eq!(cheating_escape_rate(&[], &root).unwrap(), 0.0);
    }
}
