//! Corrupt state-file handling.
//!
//! State files under `.board/` (specs, sprints, milestones, memory, chat
//! sessions, schedules, skills.lock, settings) used to fall back to an empty
//! default when JSON parsing failed. The next write then overwrote the only
//! copy of the user's data. Instead, a corrupt file is moved aside to
//! `<name>.corrupt-<timestamp>` and the parse error is returned (or surfaced
//! explicitly) so callers never silently lose state.

use anyhow::{anyhow, Context, Result};
use serde::de::DeserializeOwned;
use std::path::{Path, PathBuf};

/// Read and deserialize JSON from `path`. On parse failure the corrupt file is
/// quarantined next to itself and an error naming the backup is returned.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("failed to read {}", path.display()))?;
    match serde_json::from_str::<T>(&content) {
        Ok(value) => Ok(value),
        Err(err) => {
            let backup = quarantine(path).unwrap_or_else(|_| path.to_path_buf());
            Err(anyhow!(
                "corrupt state file {} ({}); preserved at {}",
                path.display(),
                err,
                backup.display()
            ))
        }
    }
}

/// Move a corrupt state file aside without overwriting an existing backup.
pub fn quarantine(path: &Path) -> Result<PathBuf> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("json");
    let mut candidate = path.with_extension(format!("{ext}.corrupt-{stamp}"));
    let mut n = 1;
    while candidate.exists() {
        candidate = path.with_extension(format!("{ext}.corrupt-{stamp}-{n}"));
        n += 1;
    }
    std::fs::rename(path, &candidate)
        .with_context(|| format!("failed to quarantine {}", path.display()))?;
    Ok(candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_json_parses() {
        let dir = std::env::temp_dir().join(format!("bark-json-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        std::fs::write(&path, r#"{"a":1}"#).unwrap();
        let v: serde_json::Value = read_json(&path).unwrap();
        assert_eq!(v["a"], 1);
        assert!(path.exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn corrupt_json_is_quarantined_not_silently_defaulted() {
        let dir = std::env::temp_dir().join(format!("bark-json-state-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        std::fs::write(&path, "{ not json").unwrap();
        let err = read_json::<serde_json::Value>(&path).unwrap_err().to_string();
        assert!(err.contains("corrupt state file"), "{err}");
        assert!(err.contains("corrupt-"), "{err}");
        assert!(!path.exists(), "corrupt file moved aside so a write cannot overwrite it");
        let backups: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(std::fs::read_to_string(backups[0].path()).unwrap(), "{ not json");
        std::fs::remove_dir_all(dir).ok();
    }
}
