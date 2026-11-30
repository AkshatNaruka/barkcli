//! SQLite-WAL pre-write Claim Plane (blueprint P2.4).
//!
//! Admission is deterministic and spends zero LLM tokens: overlapping write
//! scopes are serialised *before* a worktree spawns.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub card_id: String,
    /// Glob-like scopes this worker may write.
    pub scopes: Vec<String>,
    pub acquired_at: String,
    #[serde(default)]
    pub released_at: Option<String>,
}

/// Lease registry backed by SQLite WAL (or in-memory for tests).
pub struct ClaimRegistry {
    conn: Mutex<Connection>,
}

impl ClaimRegistry {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join(".board");
        std::fs::create_dir_all(&dir)?;
        Self::from_connection(Connection::open(dir.join("claims.sqlite"))?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS claims (
                card_id TEXT PRIMARY KEY,
                scopes TEXT NOT NULL,
                acquired_at TEXT NOT NULL,
                released_at TEXT
             );",
        )?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn db_path(root: &Path) -> PathBuf {
        root.join(".board").join("claims.sqlite")
    }

    /// Acquire disjoint write scopes. Fails when any active lease overlaps.
    pub fn acquire(&self, card_id: &str, scopes: &[String], now: &str) -> Result<Claim> {
        let conn = self.conn.lock().unwrap();
        let mut statement = conn.prepare(
            "SELECT card_id, scopes FROM claims WHERE released_at IS NULL",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        for (other_id, scopes_json) in rows {
            let other: Vec<String> = serde_json::from_str(&scopes_json).unwrap_or_default();
            if scopes_overlap(scopes, &other) {
                bail!(
                    "write scope conflicts with active claim `{}`; serialising instead of spending tokens",
                    other_id
                );
            }
        }
        conn.execute(
            "INSERT INTO claims (card_id, scopes, acquired_at, released_at) VALUES (?1, ?2, ?3, NULL)",
            params![card_id, serde_json::to_string(scopes)?, now],
        )?;
        Ok(Claim {
            card_id: card_id.to_string(),
            scopes: scopes.to_vec(),
            acquired_at: now.to_string(),
            released_at: None,
        })
    }

    pub fn release(&self, card_id: &str, now: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE claims SET released_at = ?1 WHERE card_id = ?2 AND released_at IS NULL",
            params![now, card_id],
        )?;
        Ok(())
    }

    pub fn active_count(&self) -> Result<usize> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM claims WHERE released_at IS NULL",
            [],
            |row| row.get(0),
        )?)
    }
}

fn scopes_overlap(a: &[String], b: &[String]) -> bool {
    a.iter().any(|left| {
        b.iter().any(|right| {
            let l = left.trim_end_matches('/');
            let r = right.trim_end_matches('/');
            l == r
                || l.starts_with(&format!("{}/", r))
                || r.starts_with(&format!("{}/", l))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_scopes_are_rejected_and_release_frees_them() {
        let registry = ClaimRegistry::in_memory().unwrap();
        let first = registry
            .acquire("card-1", &["src/runtime/*".into()], "t1")
            .unwrap();
        assert_eq!(first.scopes, vec!["src/runtime/*"]);
        assert_eq!(registry.active_count().unwrap(), 1);
        assert!(registry
            .acquire("card-2", &["src/runtime/".into()], "t2")
            .is_err());
        assert!(registry
            .acquire("card-3", &["web/src/*".into()], "t3")
            .is_ok());
        registry.release("card-1", "t4").unwrap();
        assert!(registry
            .acquire("card-2", &["src/runtime/*".into()], "t5")
            .is_ok());
    }

    #[test]
    fn project_registry_persists_to_board_dir() {
        let root = std::env::temp_dir().join(format!("bark_claims_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        {
            let registry = ClaimRegistry::open(&root).unwrap();
            registry.acquire("card-1", &["src/*".into()], "t1").unwrap();
        }
        assert!(ClaimRegistry::db_path(&root).exists());
        let reopened = ClaimRegistry::open(&root).unwrap();
        assert_eq!(reopened.active_count().unwrap(), 1);
        std::fs::remove_dir_all(root).ok();
    }
}
