//! Worktree Lifecycle v2: persisted status, setup tracking, health, checkpoint.
//!
//! The lifecycle map (`.board/worktrees/status.json`) is the source of truth
//! for what state each managed worktree is in; `git worktree list` is the
//! ground truth for what exists on disk. Setup tracking records which
//! install/build command a worktree needs so agents don't guess.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::agent::worktree::{is_managed_worktree, list_worktrees};
use crate::storage::board_dir::find_board_dir;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeStatus {
    #[default]
    Provisioning,
    Ready,
    InUse,
    GatePassed,
    Merged,
    Failed,
    Stale,
    Removed,
    Checkpointed,
}

impl std::fmt::Display for WorktreeStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            WorktreeStatus::Provisioning => "provisioning",
            WorktreeStatus::Ready => "ready",
            WorktreeStatus::InUse => "in_use",
            WorktreeStatus::GatePassed => "gate_passed",
            WorktreeStatus::Merged => "merged",
            WorktreeStatus::Failed => "failed",
            WorktreeStatus::Stale => "stale",
            WorktreeStatus::Removed => "removed",
            WorktreeStatus::Checkpointed => "checkpointed",
        };
        write!(f, "{}", s)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorktreeInfo {
    pub slug: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(default)]
    pub status: WorktreeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub card_id: Option<String>,
    /// Detected setup command (cargo build, npm install, ...) + outcome.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_cmd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup_duration_ms: Option<u64>,
    /// Checkpoint ref (`refs/bark/checkpoints/<slug>/<label>`) if saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_ref: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl WorktreeInfo {
    pub fn new(slug: impl Into<String>, path: impl Into<String>) -> Self {
        let now = Utc::now();
        Self {
            slug: slug.into(),
            path: path.into(),
            branch: None,
            head_sha: None,
            status: WorktreeStatus::Provisioning,
            run_id: None,
            card_id: None,
            setup_cmd: None,
            setup_status: None,
            setup_duration_ms: None,
            checkpoint_ref: None,
            created_at: now,
            updated_at: now,
        }
    }
    pub fn touch(&mut self) {
        self.updated_at = Utc::now();
    }
}

pub fn status_path() -> Result<PathBuf> {
    let board_dir = find_board_dir()?;
    Ok(board_dir.join("worktrees").join("status.json"))
}

pub fn load_status() -> HashMap<String, WorktreeInfo> {
    find_board_dir().map(|d| load_status_at(&d)).unwrap_or_default()
}

pub fn save_status(map: &HashMap<String, WorktreeInfo>) -> Result<()> {
    save_status_at(&find_board_dir()?, map)
}

/// The one reader of `<board_dir>/worktrees/status.json`; missing or
/// unreadable ⇒ empty map.
pub fn load_status_at(board_dir: &Path) -> HashMap<String, WorktreeInfo> {
    std::fs::read_to_string(board_dir.join("worktrees").join("status.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// The one writer: locked, atomic (temp file + rename).
pub fn save_status_at(board_dir: &Path, map: &HashMap<String, WorktreeInfo>) -> Result<()> {
    let path = board_dir.join("worktrees").join("status.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let json = serde_json::to_string_pretty(map)?;
    crate::util::lock::with_lock(&path, || {
        write_status_unlocked(&path, &json)
    })
}

fn write_status_unlocked(path: &Path, json: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Atomic read-modify-write on `<board_dir>/worktrees/status.json`.
/// Holds the advisory file lock across both the read and the write so
/// concurrent agent workers never lose lifecycle updates.
pub fn update_status_at<F, R>(board_dir: &Path, f: F) -> Result<R>
where
    F: FnOnce(&mut HashMap<String, WorktreeInfo>) -> R,
{
    let path = board_dir.join("worktrees").join("status.json");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    crate::util::lock::with_lock(&path, || {
        let mut map = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let out = f(&mut map);
        let json = serde_json::to_string_pretty(&map)?;
        write_status_unlocked(&path, &json)?;
        Ok(out)
    })
}

pub fn record_acquire(slug: &str, path: &Path, branch: Option<String>, run_id: Option<String>, card_id: Option<String>) -> Result<()> {
    record_acquire_at(&find_board_dir()?, slug, path, branch, run_id, card_id)
}

pub fn record_acquire_at(
    board_dir: &Path,
    slug: &str,
    path: &Path,
    branch: Option<String>,
    run_id: Option<String>,
    card_id: Option<String>,
) -> Result<()> {
    update_status_at(board_dir, |map| {
        let mut info = WorktreeInfo::new(slug, path.to_string_lossy());
        info.branch = branch;
        info.run_id = run_id;
        info.card_id = card_id;
        info.status = WorktreeStatus::InUse;
        map.insert(slug.to_string(), info);
    })
}

pub fn record_status(slug: &str, status: WorktreeStatus) -> Result<()> {
    record_status_at(&find_board_dir()?, slug, status)
}

pub fn record_status_at(board_dir: &Path, slug: &str, status: WorktreeStatus) -> Result<()> {
    let path = board_dir.join("worktrees").join("status.json");
    if !path.exists() {
        return Ok(());
    }
    crate::util::lock::with_lock(&path, || {
        let mut map: HashMap<String, WorktreeInfo> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if let Some(info) = map.get_mut(slug) {
            info.status = status;
            info.touch();
            let json = serde_json::to_string_pretty(&map)?;
            write_status_unlocked(&path, &json)?;
        }
        Ok(())
    })
}

/// Detect setup command for a worktree path.
pub fn detect_setup(path: &Path) -> Option<String> {
    if path.join("Cargo.toml").exists() {
        Some("cargo build --quiet".into())
    } else if path.join("package.json").exists() {
        Some("npm install --silent".into())
    } else if path.join("pyproject.toml").exists() {
        Some("pip install -e . --quiet".into())
    } else if path.join("go.mod").exists() {
        Some("go mod download".into())
    } else {
        None
    }
}

/// Record setup tracking for a slug.
pub fn record_setup(slug: &str, path: &Path) -> Result<Option<WorktreeInfo>> {
    record_setup_at(&find_board_dir()?, slug, path)
}

/// Record setup tracking for a slug under an explicit `.board` directory.
pub fn record_setup_at(board_dir: &Path, slug: &str, path: &Path) -> Result<Option<WorktreeInfo>> {
    let cmd = detect_setup(path);
    update_status_at(board_dir, |map| {
        map.get_mut(slug).map(|info| {
            info.setup_cmd = cmd;
            if info.setup_cmd.is_some() {
                info.setup_status = Some("pending".into());
            }
            info.touch();
            info.clone()
        })
    })
}

/// Snapshot all live worktrees with health. Reconciles disk vs persisted map.
pub fn list_with_health() -> Result<Vec<WorktreeInfo>> {
    let persisted = load_status();
    let live = list_worktrees().unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (path, branch, commit) in live {
        if !is_managed_worktree(&path) {
            continue;
        }
        let slug = PathBuf::from(&path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();
        seen.insert(slug.clone());
        if let Some(info) = persisted.get(&slug) {
            let mut info = info.clone();
            if info.branch.is_none() {
                info.branch = Some(branch);
            }
            if info.head_sha.is_none() {
                info.head_sha = Some(commit);
            }
            out.push(info);
        } else {
            let mut info = WorktreeInfo::new(slug, path.clone());
            info.branch = Some(branch);
            info.head_sha = Some(commit);
            out.push(info);
        }
    }
    // Include persisted-but-missing as stale/removed for audit.
    for (slug, info) in persisted {
        if !seen.contains(&slug) {
            let mut info = info;
            if !matches!(info.status, WorktreeStatus::Removed | WorktreeStatus::Merged) {
                info.status = WorktreeStatus::Stale;
            }
            out.push(info);
        }
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    Ok(out)
}

/// Save a hidden git ref checkpoint for a worktree.
pub fn checkpoint(slug: &str, label: &str) -> Result<String> {
    let map = load_status();
    let info = map.get(slug).ok_or_else(|| anyhow::anyhow!("worktree '{}' not tracked", slug))?;
    let path = PathBuf::from(&info.path);
    if !path.exists() {
        anyhow::bail!("worktree path missing: {}", info.path);
    }
    let clean_label = crate::util::slug::to_slug(label);
    let clean_label = if clean_label.is_empty() { "auto".to_string() } else { clean_label };
    let r#ref = format!("refs/bark/checkpoints/{}/{}", slug, clean_label);
    git_out(&path, &["update-ref", &r#ref, "HEAD"])?;
    let board_dir = find_board_dir()?;
    let ref_clone = r#ref.clone();
    update_status_at(&board_dir, |map| {
        if let Some(info) = map.get_mut(slug) {
            info.checkpoint_ref = Some(ref_clone);
            info.status = WorktreeStatus::Checkpointed;
            info.touch();
        }
    })?;
    Ok(r#ref)
}

use crate::util::git::git_out;

pub fn root_for_slug(slug: &str) -> Result<PathBuf> {
    let board_dir = find_board_dir()?;
    Ok(board_dir.join("worktrees").join(slug))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_setup_cargo() {
        let dir = std::env::temp_dir().join(format!("bark-setup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]").unwrap();
        let cmd = detect_setup(&dir);
        assert_eq!(cmd.as_deref(), Some("cargo build --quiet"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn status_json_read_once() {
        // One reader/writer for status.json, addressable by explicit board dir
        // (cleanup works on an explicit repo root, not the CWD board).
        let board = std::env::temp_dir().join(format!("bark-status-{}", uuid::Uuid::new_v4())).join(".board");
        let mut map = HashMap::new();
        map.insert("s".to_string(), WorktreeInfo::new("s", "/p"));
        save_status_at(&board, &map).unwrap();
        assert!(!board.join("worktrees").join("status.json.tmp").exists(), "atomic rename leaves no temp file");
        let back = load_status_at(&board);
        assert_eq!(back["s"].slug, "s");
        assert!(load_status_at(&board.join("missing")).is_empty());
        std::fs::remove_dir_all(board.parent().unwrap()).ok();
    }

    #[test]
    fn status_roundtrip() {
        let mut info = WorktreeInfo::new("test-slug", "/tmp/path");
        info.status = WorktreeStatus::Ready;
        let json = serde_json::to_string(&info).unwrap();
        let back: WorktreeInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(back.status, WorktreeStatus::Ready);
    }
}
