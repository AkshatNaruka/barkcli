//! Recent-projects registry shared with the desktop app (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

pub(crate) fn project_root_or_cwd() -> std::path::PathBuf {
    barkcli_core::storage::board_dir::find_project_root()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default())
}

pub(crate) fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

/// Cross-project registry. The desktop shell keeps its own recents in
/// `app.json`; the CLI/server keeps `~/.barkcli/recent-projects.json` so a
/// browser session can still see threads from other folders it has opened.
pub(crate) fn recent_projects_registry_path() -> Option<std::path::PathBuf> {
    home_dir().map(|home| home.join(".barkcli").join("recent-projects.json"))
}

/// Remember a project root the server has served. Best-effort: a read-only
/// home directory must never keep the server from starting.
pub(crate) fn register_recent_project_root(root: &std::path::Path) {
    let Some(path) = recent_projects_registry_path() else {
        return;
    };
    if !root.is_dir() {
        return;
    }
    let mut roots: Vec<String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<Vec<String>>(&content).ok())
        .unwrap_or_default();
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let display = canonical.display().to_string();
    roots.retain(|entry| entry != &display);
    roots.insert(0, display);
    roots.truncate(24);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(content) = serde_json::to_string_pretty(&roots) {
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, content).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

/// Read recent project paths saved by the desktop shell (`~/Library/Application Support/barkcli/app.json`)
/// plus the server-side registry. Root lists are de-duplicated.
pub(crate) fn read_desktop_recent_project_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    let Some(home) = home_dir() else {
        return roots;
    };
    let candidates = [
        home.join("Library")
            .join("Application Support")
            .join("barkcli")
            .join("app.json"),
        home.join(".config").join("barkcli").join("app.json"),
    ];
    for candidate in candidates {
        if let Ok(content) = std::fs::read_to_string(&candidate) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(recent) = json.get("recent").and_then(|v| v.as_array()) {
                    for entry in recent {
                        if let Some(p) = entry.get("path").and_then(|v| v.as_str()) {
                            let pb = std::path::PathBuf::from(p);
                            if pb.is_dir() && !roots.contains(&pb) {
                                roots.push(pb);
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(path) = recent_projects_registry_path() {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Ok(entries) = serde_json::from_str::<Vec<String>>(&content) {
                for entry in entries {
                    let pb = std::path::PathBuf::from(entry);
                    if pb.is_dir() && !roots.contains(&pb) {
                        roots.push(pb);
                    }
                }
            }
        }
    }
    roots
}

/// Validate that `candidate` is the active project root or a canonical path
/// explicitly registered in the workspace project registry.
pub(crate) fn validate_allowed_project_root(
    candidate: &str,
    active_root: &std::path::Path,
) -> anyhow::Result<std::path::PathBuf> {
    let mut allowed = vec![active_root.to_path_buf()];
    allowed.extend(read_desktop_recent_project_roots());
    barkcli_core::repo::validate_registered_root(candidate, &allowed)
}

pub(crate) fn project_display_name(root: &std::path::Path) -> String {
    if root
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "scratch")
        && root
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == ".barkcli")
    {
        return "No project".to_string();
    }
    root.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project")
        .to_string()
}
