//! Declarative TOML policy engine (blueprint P1.3 layer 1).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Decision {
    Allow,
    Deny,
}

/// Policy loaded from `.board/sandbox/policy.toml`.
///
/// ```toml
/// default = "deny"
/// allow = ["cargo test", "npm test"]
/// deny = ["rm -rf", "curl "]
/// readonly_paths = ["tests/", "Cargo.toml"]
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    #[serde(default = "default_mode")]
    pub default: String,
    #[serde(default)]
    pub allow: Vec<String>,
    #[serde(default)]
    pub deny: Vec<String>,
    #[serde(default)]
    pub readonly_paths: Vec<String>,
}

fn default_mode() -> String {
    "allow".to_string()
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            default: "allow".into(),
            allow: Vec::new(),
            deny: vec![
                "rm -rf /".into(),
                "sudo ".into(),
                "curl ".into(),
                "wget ".into(),
            ],
            readonly_paths: Vec::new(),
        }
    }
}

impl Policy {
    pub fn path(root: &Path) -> PathBuf {
        root.join(".board").join("sandbox").join("policy.toml")
    }

    pub fn load(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).with_context(|| format!("parsing {}", path.display())),
            Err(_) => Ok(Self::default()),
        }
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let path = Self::path(root);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Decide a command. Explicit deny always wins; then explicit allow;
    /// otherwise fall back to the configured default.
    pub fn decide(&self, command: &str) -> Decision {
        let command = command.trim();
        if self.deny.iter().any(|pattern| !pattern.is_empty() && command.contains(pattern)) {
            return Decision::Deny;
        }
        if self
            .allow
            .iter()
            .any(|pattern| !pattern.is_empty() && command.contains(pattern))
        {
            return Decision::Allow;
        }
        if self.default.eq_ignore_ascii_case("deny") {
            Decision::Deny
        } else {
            Decision::Allow
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_deny_wins_over_allow_and_default() {
        let policy = Policy {
            default: "allow".into(),
            allow: vec!["rm".into()],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec![],
        };
        assert_eq!(policy.decide("rm -rf /tmp/x"), Decision::Deny);
        assert_eq!(policy.decide("cargo test"), Decision::Allow);
    }

    #[test]
    fn default_deny_blocks_unlisted_commands() {
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec![],
            readonly_paths: vec![],
        };
        assert_eq!(policy.decide("cargo test -p core"), Decision::Allow);
        assert_eq!(policy.decide("python script.py"), Decision::Deny);
    }

    #[test]
    fn policy_roundtrips_through_toml() {
        let root = std::env::temp_dir().join(format!("bark_policy_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let policy = Policy {
            default: "deny".into(),
            allow: vec!["cargo test".into()],
            deny: vec!["rm -rf".into()],
            readonly_paths: vec!["tests/".into()],
        };
        policy.save(&root).unwrap();
        assert_eq!(Policy::load(&root).unwrap().default, "deny");
        std::fs::remove_dir_all(root).ok();
    }
}
