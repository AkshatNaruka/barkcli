//! Fresh-context default-FAIL acceptance contracts (blueprint P1.5).
//!
//! Every criterion is initialised to `passes: false`. Only an independent
//! evaluator with evidence can flip it to true — an agent's self-report never
//! completes a card.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Criterion {
    pub name: String,
    /// Always false until an evaluator supplies evidence.
    #[serde(default)]
    pub passes: bool,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalContract {
    pub card_id: String,
    pub criteria: Vec<Criterion>,
}

impl EvalContract {
    /// Create a contract where every criterion starts failing.
    pub fn new(card_id: impl Into<String>, names: &[String]) -> Self {
        Self {
            card_id: card_id.into(),
            criteria: names
                .iter()
                .map(|name| Criterion {
                    name: name.clone(),
                    passes: false,
                    evidence: None,
                })
                .collect(),
        }
    }

    pub fn complete(&self) -> bool {
        !self.criteria.is_empty() && self.criteria.iter().all(|criterion| criterion.passes)
    }

    /// Flip criteria only when the evaluator supplies a passing check result.
    pub fn evaluate(&mut self, results: &[(String, bool, String)]) {
        for criterion in &mut self.criteria {
            if let Some((_, passed, evidence)) = results
                .iter()
                .find(|(name, _, _)| *name == criterion.name)
            {
                criterion.passes = *passed;
                criterion.evidence = Some(evidence.clone());
            }
        }
    }

    fn path(root: &Path, card_id: &str) -> PathBuf {
        root.join(".board")
            .join("contracts")
            .join(format!("{}.json", card_id))
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Self::path(root, &self.card_id);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    pub fn load(root: &Path, card_id: &str) -> Result<Self> {
        let path = Self::path(root, card_id);
        let content = std::fs::read_to_string(&path)
            .with_context(|| format!("no contract at {}", path.display()))?;
        Ok(serde_json::from_str(&content)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn criteria_start_failing_and_need_evidence() {
        let root = std::env::temp_dir().join(format!("bark_contract_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let names = vec!["cli works".to_string(), "tests pass".to_string()];
        let mut contract = EvalContract::new("card-1", &names);
        assert!(contract.criteria.iter().all(|c| !c.passes));
        assert!(!contract.complete());

        contract.save(&root).unwrap();
        let mut loaded = EvalContract::load(&root, "card-1").unwrap();
        assert!(!loaded.complete());
        loaded.evaluate(&[
            ("cli works".into(), true, "ran barkcli eval --help".into()),
            ("tests pass".into(), true, "cargo test green".into()),
        ]);
        assert!(loaded.complete());
        loaded.save(&root).unwrap();
        assert!(EvalContract::load(&root, "card-1").unwrap().complete());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn self_report_without_evidence_does_not_pass() {
        let mut contract = EvalContract::new("card-2", &["done".to_string()]);
        contract.evaluate(&[("done".into(), false, "".into())]);
        assert!(!contract.complete());
    }
}
