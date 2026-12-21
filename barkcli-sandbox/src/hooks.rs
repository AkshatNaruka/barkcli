//! Deterministic lifecycle hooks (blueprint P1.3 layer 2).
//!
//! A hook can block an action *before* it executes. The four events mirror the
//! Claude Code lifecycle: `PreToolUse`, `WorktreeCreate`, `SubagentStop`,
//! `Stop`. Hook results are typed receipts, not log strings.

use std::path::{Component, Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::policy::{Decision, Policy};

const MAX_SYMLINK_DEPTH: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HookEvent {
    PreToolUse,
    WorktreeCreate,
    SubagentStop,
    Stop,
}

impl HookEvent {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreToolUse => "PreToolUse",
            Self::WorktreeCreate => "WorktreeCreate",
            Self::SubagentStop => "SubagentStop",
            Self::Stop => "Stop",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookContext {
    pub event: HookEvent,
    /// Shell command or tool name being attempted.
    pub command: String,
    /// Paths the action would touch.
    #[serde(default)]
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookResult {
    pub event: HookEvent,
    pub blocked: bool,
    pub reason: Option<String>,
    pub checked_at: DateTime<Utc>,
}

/// Runs policy checks for lifecycle events.
pub struct HookRunner {
    policy: Policy,
    root: PathBuf,
}

impl HookRunner {
    pub fn new(policy: Policy) -> Self {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Self { policy, root }
    }

    pub fn with_root(policy: Policy, root: impl Into<PathBuf>) -> Self {
        Self {
            policy,
            root: root.into(),
        }
    }

    pub fn run(&self, context: &HookContext) -> HookResult {
        let decision = self.policy.decide(&context.command);
        let path_blocked = context.event == HookEvent::PreToolUse
            && !context.paths.is_empty()
            && self.any_path_blocked(&context.paths);
        let blocked = decision == Decision::Deny || path_blocked;
        HookResult {
            event: context.event,
            blocked,
            reason: if blocked {
                Some(format!(
                    "{} blocked by sandbox policy for `{}`",
                    context.event.as_str(),
                    context.command
                ))
            } else {
                None
            },
            checked_at: Utc::now(),
        }
    }

    /// Returns `true` if any candidate path escapes the workspace root, cannot
    /// be normalized safely (fail-closed), or falls under a configured
    /// `readonly_paths` entry.
    fn any_path_blocked(&self, paths: &[String]) -> bool {
        let Ok(normalized_root) = normalize_root(&self.root) else {
            return true;
        };

        let mut normalized_readonly = Vec::with_capacity(self.policy.readonly_paths.len());
        for ro in &self.policy.readonly_paths {
            match normalize_path_against_root(ro, &normalized_root) {
                Ok(path) => normalized_readonly.push(path),
                Err(()) => return true,
            }
        }

        for raw in paths {
            let Ok(normalized_candidate) = normalize_path_against_root(raw, &normalized_root)
            else {
                return true;
            };
            if !normalized_candidate.starts_with(&normalized_root) {
                return true;
            }
            if normalized_readonly
                .iter()
                .any(|ro| normalized_candidate.starts_with(ro))
            {
                return true;
            }
        }

        false
    }
}

fn normalize_root(root: &Path) -> Result<PathBuf, ()> {
    if root.as_os_str().is_empty() {
        return Err(());
    }
    let abs = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir().map_err(|_| ())?.join(root)
    };
    resolve_absolute_path(&abs, 0)
}

fn normalize_path_against_root(raw: &str, normalized_root: &Path) -> Result<PathBuf, ()> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(());
    }
    let raw_path = Path::new(raw);
    let candidate = if raw_path.is_absolute() {
        raw_path.to_path_buf()
    } else {
        normalized_root.join(raw_path)
    };
    resolve_absolute_path(&candidate, 0)
}

fn resolve_absolute_path(path: &Path, depth: usize) -> Result<PathBuf, ()> {
    if depth > MAX_SYMLINK_DEPTH {
        return Err(());
    }
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(segment) => {
                resolved.push(segment);
                match std::fs::symlink_metadata(&resolved) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        match std::fs::canonicalize(&resolved) {
                            Ok(canon) => resolved = canon,
                            Err(_) => {
                                // Handle broken symlinks by resolving the link target lexically.
                                let target = std::fs::read_link(&resolved).map_err(|_| ())?;
                                let next = if target.is_absolute() {
                                    target
                                } else {
                                    resolved.parent().ok_or(())?.join(target)
                                };
                                resolved = resolve_absolute_path(&next, depth + 1)?;
                            }
                        }
                    }
                    Ok(_) => {
                        if let Ok(canon) = std::fs::canonicalize(&resolved) {
                            resolved = canon;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(()),
                }
            }
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bark_hooks_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pre_tool_use_blocks_denied_command_and_readonly_paths() {
        let policy = Policy {
            default: "allow".into(),
            allow: vec![],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec!["tests/".into()],
        };
        let runner = HookRunner::new(policy);
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "rm -rf /tmp/x".into(),
                paths: vec![],
            })
            .blocked);
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "vim tests/test.rs".into(),
                paths: vec!["tests/test.rs".into()],
            })
            .blocked);
        assert!(!runner
            .run(&HookContext {
                event: HookEvent::Stop,
                command: "done".into(),
                paths: vec!["tests/test.rs".into()],
            })
            .blocked);
    }

    #[test]
    fn normalizes_dot_dotdot_and_absolute_readonly_paths() {
        let root = temp_workspace("normalize");
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec!["tests/".into(), "Cargo.toml".into()],
        };
        let runner = HookRunner::with_root(policy, &root);

        let check = |path: String| {
            runner
                .run(&HookContext {
                    event: HookEvent::PreToolUse,
                    command: "cargo test".into(),
                    paths: vec![path],
                })
                .blocked
        };

        // Bypass attempts into readonly_paths must be blocked.
        assert!(check("./tests/example.rs".into()));
        assert!(check("src/../tests/example.rs".into()));
        assert!(check("src/nested/../../tests/example.rs".into()));
        assert!(check("./Cargo.toml".into()));
        assert!(check(root.join("tests/example.rs").to_string_lossy().into_owned()));

        // Workspace escape attempts must fail closed.
        assert!(check("../outside.rs".into()));
        assert!(check("/etc/passwd".into()));
        assert!(check(String::new()));

        // Legitimate non-readonly paths (including prefix-similar siblings) must pass.
        assert!(!check("src/main.rs".into()));
        assert!(!check("./src/lib.rs".into()));
        assert!(!check("tests_other/example.rs".into()));

        std::fs::remove_dir_all(root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn symlink_into_readonly_or_outside_root_is_blocked() {
        use std::os::unix::fs::symlink;

        let root = temp_workspace("symlinks");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("tests/example.rs"), "// test").unwrap();
        symlink(root.join("tests"), root.join("link_to_tests")).unwrap();
        symlink(root.join("tests/nonexistent.rs"), root.join("broken_ro_link")).unwrap();
        symlink("/etc", root.join("link_outside")).unwrap();

        let policy = Policy {
            default: "allow".into(),
            allow: vec![],
            deny: vec![],
            readonly_paths: vec!["tests/".into()],
        };
        let runner = HookRunner::with_root(policy, &root);

        let check = |path: &str| {
            runner
                .run(&HookContext {
                    event: HookEvent::PreToolUse,
                    command: "edit".into(),
                    paths: vec![path.into()],
                })
                .blocked
        };

        assert!(check("link_to_tests/example.rs"));
        assert!(check("link_to_tests/new_file.rs"));
        assert!(check("broken_ro_link"));
        assert!(check("link_outside/passwd"));
        assert!(!check("src/lib.rs"));

        std::fs::remove_dir_all(root).ok();
    }
}
