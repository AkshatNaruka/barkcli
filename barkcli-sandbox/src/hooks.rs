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
        let path_blocked =
            context.event == HookEvent::PreToolUse && self.any_path_blocked(&context.paths);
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

    fn any_path_blocked(&self, paths: &[String]) -> bool {
        if paths.is_empty() {
            return false;
        }
        let Ok(canonical_root) = normalize_root(&self.root) else {
            return true;
        };

        let mut normalized_readonly = Vec::with_capacity(self.policy.readonly_paths.len());
        for ro in &self.policy.readonly_paths {
            if ro.trim().is_empty() {
                continue;
            }
            match normalize_under_root(&canonical_root, ro) {
                Ok(norm) => normalized_readonly.push(norm),
                Err(()) => return true,
            }
        }

        for candidate in paths {
            let Ok(norm_candidate) = normalize_under_root(&canonical_root, candidate) else {
                return true;
            };
            // Fail closed if the candidate path escapes the workspace root.
            if !norm_candidate.starts_with(&canonical_root) {
                return true;
            }
            if normalized_readonly
                .iter()
                .any(|ro| norm_candidate.starts_with(ro))
            {
                return true;
            }
        }
        false
    }
}

fn normalize_root(root: &Path) -> Result<PathBuf, ()> {
    let abs = if root.is_absolute() {
        root.to_path_buf()
    } else {
        std::env::current_dir().map_err(|_| ())?.join(root)
    };
    normalize_path(&abs, 0)
}

fn normalize_under_root(canonical_root: &Path, raw: &str) -> Result<PathBuf, ()> {
    if raw.is_empty() || raw.contains('\0') {
        return Err(());
    }
    let path = Path::new(raw);
    let combined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        canonical_root.join(path)
    };
    normalize_path(&combined, 0)
}

/// Normalize an absolute path by resolving `.`, `..`, and symlinks on any
/// existing prefix (including dangling symlinks) without requiring the target
/// file to exist on disk.
fn normalize_path(path: &Path, depth: usize) -> Result<PathBuf, ()> {
    if depth > MAX_SYMLINK_DEPTH {
        return Err(());
    }
    let mut resolved = PathBuf::new();

    for component in path.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if std::fs::symlink_metadata(&resolved).is_ok() {
                    if let Ok(canon) = std::fs::canonicalize(&resolved) {
                        resolved = canon;
                    }
                }
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if let Ok(meta) = std::fs::symlink_metadata(&resolved) {
                    if meta.file_type().is_symlink() {
                        match std::fs::canonicalize(&resolved) {
                            Ok(canon) => resolved = canon,
                            Err(_) => {
                                // Dangling symlink: resolve its target relative to the symlink's parent.
                                let target = std::fs::read_link(&resolved).map_err(|_| ())?;
                                let next = if target.is_absolute() {
                                    target
                                } else {
                                    resolved
                                        .parent()
                                        .unwrap_or_else(|| Path::new("/"))
                                        .join(target)
                                };
                                resolved = normalize_path(&next, depth + 1)?;
                            }
                        }
                    } else if let Ok(canon) = std::fs::canonicalize(&resolved) {
                        resolved = canon;
                    }
                }
            }
        }
    }

    if !resolved.is_absolute() {
        return Err(());
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_workspace(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bark_hooks_{}_{}_{}",
            label,
            std::process::id(),
            Utc::now().timestamp_nanos_opt().unwrap_or(0)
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
    fn blocks_dot_slash_dot_dot_and_absolute_readonly_path_bypasses() {
        let root = temp_workspace("norm");
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec!["tests/".into(), "Cargo.toml".into()],
        };
        let runner = HookRunner::with_root(policy, &root);

        // ./ prefix bypass attempt
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["./tests/example.rs".into()],
            })
            .blocked);

        // .. traversal bypass attempt (even when `src/` does not exist on disk)
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["src/../tests/example.rs".into()],
            })
            .blocked);

        // Absolute path pointing into readonly directory
        let abs_readonly = root.join("tests/example.rs").to_string_lossy().into_owned();
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec![abs_readonly],
            })
            .blocked);

        // Escaping workspace root via .. or absolute path must fail closed
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["../outside.rs".into()],
            })
            .blocked);
        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["/etc/passwd".into()],
            })
            .blocked);

        // Sibling directory sharing a string prefix with `tests` must NOT be falsely blocked
        assert!(!runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["tests_other/example.rs".into()],
            })
            .blocked);

        // Legitimate non-readonly workspace path passes
        assert!(!runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["./src/lib.rs".into()],
            })
            .blocked);

        std::fs::remove_dir_all(&root).ok();
    }

    #[cfg(unix)]
    #[test]
    fn blocks_symlink_escapes_and_symlinks_into_readonly_paths() {
        use std::os::unix::fs::symlink;

        let root = temp_workspace("symlink");
        let outside = temp_workspace("symlink_outside");
        std::fs::create_dir_all(root.join("tests")).unwrap();

        // Symlink inside workspace pointing to readonly dir `tests`
        symlink(root.join("tests"), root.join("link_to_tests")).unwrap();
        // Dangling symlink pointing to non-existent file inside readonly dir `tests`
        symlink("tests/future.rs", root.join("dangling_readonly")).unwrap();
        // Symlink pointing outside workspace root
        symlink(&outside, root.join("link_outside")).unwrap();
        // Symlink loop must fail closed without hanging
        symlink("loop_b", root.join("loop_a")).unwrap();
        symlink("loop_a", root.join("loop_b")).unwrap();

        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec!["tests/".into()],
        };
        let runner = HookRunner::with_root(policy, &root);

        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["link_to_tests/new_file.rs".into()],
            })
            .blocked);

        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["dangling_readonly".into()],
            })
            .blocked);

        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["link_outside/secret.txt".into()],
            })
            .blocked);

        assert!(runner
            .run(&HookContext {
                event: HookEvent::PreToolUse,
                command: "cargo test".into(),
                paths: vec!["loop_a".into()],
            })
            .blocked);

        std::fs::remove_dir_all(&root).ok();
        std::fs::remove_dir_all(&outside).ok();
    }
}
