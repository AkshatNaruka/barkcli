//! Earned curated memory (blueprint P4.1–P4.4).
//!
//! Raw failure dumps poison prompts. Only gate-verified strategies survive the
//! noise filter, are stored as atomic ACE-style deltas, and are retrieved with
//! a strict k<=4 cap. Evaluation is always on held-out tasks.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeltaAction {
    Append,
    Refine,
    Deprecate,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StrategyDelta {
    pub id: String,
    pub repo: String,
    pub language: String,
    pub text: String,
    pub hits: u32,
    pub action: DeltaAction,
    #[serde(default)]
    pub gate_verified: bool,
}

/// Noise filter: drop transient infrastructure, timeouts and flaky failures
/// before they can enter memory (GEPA-Curator pattern).
pub fn is_noisy_failure(message: &str) -> bool {
    let lower = message.to_lowercase();
    [
        "timeout",
        "timed out",
        "network",
        "connection reset",
        "rate limit",
        "flaky",
        "transient",
        "disk full",
    ]
    .iter()
    .any(|term| lower.contains(term))
}

/// Distil a verified run into at most one reusable strategy. Returns `None`
/// for noisy or unverified trajectories.
pub fn distil(run: &serde_json::Value) -> Option<StrategyDelta> {
    let verified = run.get("gate_verified").and_then(|v| v.as_bool()).unwrap_or(false);
    if !verified {
        return None;
    }
    let text = run.get("summary").and_then(|v| v.as_str()).unwrap_or("").trim();
    if text.is_empty() || is_noisy_failure(text) {
        return None;
    }
    Some(StrategyDelta {
        id: run
            .get("id")
            .and_then(|v| v.as_str())
            .unwrap_or("strategy")
            .to_string(),
        repo: run
            .get("repo")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown")
            .to_string(),
        language: run
            .get("language")
            .and_then(|v| v.as_str())
            .unwrap_or("rust")
            .to_string(),
        text: text.to_string(),
        hits: 0,
        action: DeltaAction::Append,
        gate_verified: true,
    })
}

/// Atomic delta store partitioned by repo + language.
pub struct StrategyStore {
    conn: Mutex<Connection>,
}

impl StrategyStore {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join(".board").join("memory");
        std::fs::create_dir_all(&dir)?;
        Self::from_connection(Connection::open(dir.join("strategies.sqlite"))?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    pub fn db_path(root: &Path) -> PathBuf {
        root.join(".board").join("memory").join("strategies.sqlite")
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS strategies (
                id TEXT PRIMARY KEY, repo TEXT NOT NULL, language TEXT NOT NULL,
                text TEXT NOT NULL, hits INTEGER NOT NULL, action TEXT NOT NULL,
                gate_verified INTEGER NOT NULL);",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn upsert(&self, delta: &StrategyDelta) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let verified = delta.gate_verified as i64;
        let action = match delta.action {
            DeltaAction::Append => "append",
            DeltaAction::Refine => "refine",
            DeltaAction::Deprecate => "deprecate",
        };
        conn.execute(
            "INSERT OR REPLACE INTO strategies VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                delta.id,
                delta.repo,
                delta.language,
                delta.text,
                delta.hits,
                action,
                verified
            ],
        )?;
        Ok(())
    }

    /// Retrieve at most `k` (capped at 4) strategies for a repo/language.
    pub fn retrieve(&self, repo: &str, language: &str, k: usize) -> Result<Vec<StrategyDelta>> {
        let conn = self.conn.lock().unwrap();
        let cap = k.min(4);
        let mut statement = conn.prepare(
            "SELECT id, repo, language, text, hits, action, gate_verified FROM strategies \
             WHERE repo = ?1 AND language = ?2 AND gate_verified = 1 ORDER BY hits DESC, id LIMIT ?3",
        )?;
        let rows = statement
            .query_map(params![repo, language, cap], |row| {
                let action: String = row.get(5)?;
                Ok(StrategyDelta {
                    id: row.get(0)?,
                    repo: row.get(1)?,
                    language: row.get(2)?,
                    text: row.get(3)?,
                    hits: row.get(4)?,
                    action: match action.as_str() {
                        "refine" => DeltaAction::Refine,
                        "deprecate" => DeltaAction::Deprecate,
                        _ => DeltaAction::Append,
                    },
                    gate_verified: row.get::<_, i64>(6)? == 1,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

/// Held-out validation: compare pass rates with and without memory. A strategy
/// set only graduates when the held-out delta is positive.
pub fn held_out_uplift(baseline: &[bool], with_memory: &[bool]) -> f64 {
    if baseline.is_empty() || baseline.len() != with_memory.len() {
        return 0.0;
    }
    let rate = |values: &[bool]| values.iter().filter(|passed| **passed).count() as f64 / values.len() as f64;
    rate(with_memory) - rate(baseline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn noise_filter_drops_transient_failures() {
        assert!(is_noisy_failure("network timeout while cloning"));
        assert!(!is_noisy_failure("assertion failed in gate"));
        assert!(distil(&json!({"gate_verified": false, "summary": "great idea"})).is_none());
        assert!(distil(&json!({"gate_verified": true, "summary": "network timeout"})).is_none());
    }

    #[test]
    fn deltas_are_scoped_and_capped_at_four() {
        let store = StrategyStore::in_memory().unwrap();
        for i in 0..6 {
            store
                .upsert(&StrategyDelta {
                    id: format!("s{i}"),
                    repo: "barkcli".into(),
                    language: "rust".into(),
                    text: format!("strategy {i}"),
                    hits: i,
                    action: DeltaAction::Append,
                    gate_verified: true,
                })
                .unwrap();
        }
        assert_eq!(store.retrieve("barkcli", "rust", 10).unwrap().len(), 4);
        assert_eq!(store.retrieve("other", "rust", 4).unwrap().len(), 0);
    }

    #[test]
    fn held_out_uplift_rejects_repair_without_generalization() {
        assert_eq!(held_out_uplift(&[true, false], &[true, false]), 0.0);
        assert_eq!(held_out_uplift(&[false, false], &[true, false]), 0.5);
    }
}
