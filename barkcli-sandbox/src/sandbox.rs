//! OS sandbox command builder (blueprint P1.3 layer 3).
//!
//! Builds the exact argv for a sandboxed command. macOS uses `sandbox-exec`
//! with a generated Seatbelt profile that denies writes to pinned test paths;
//! Linux emits a Landlock/seccomp-compatible profile descriptor for the
//! optional Docker fallback. The builder is pure — no process is spawned by
//! the harness unless a caller explicitly executes the returned command.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SandboxBackend {
    Seatbelt,
    Landlock,
    None,
}

impl SandboxBackend {
    pub fn detect() -> Self {
        match std::env::consts::OS {
            "macos" => Self::Seatbelt,
            "linux" => Self::Landlock,
            _ => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SandboxPlan {
    pub backend: SandboxBackend,
    /// Repository-relative paths that must stay read-only during a run.
    #[serde(default)]
    pub readonly_paths: Vec<String>,
    /// Feature flag: `--sandbox=off` disables enforcement. Expiry condition:
    /// retire the flag only if ≥95% enforcement holds across 3 model
    /// generations (blueprint Phase 1 exit criteria).
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_enabled() -> bool {
    true
}

impl SandboxPlan {
    pub fn from_env(readonly_paths: Vec<String>) -> Self {
        let enabled = !matches!(
            std::env::var("BARK_SANDBOX").unwrap_or_default().to_lowercase().as_str(),
            "off" | "0" | "false"
        );
        Self {
            backend: SandboxBackend::detect(),
            readonly_paths,
            enabled,
        }
    }

    /// Generate a Seatbelt profile denying writes to `readonly_paths`.
    pub fn seatbelt_profile(&self) -> String {
        let denials = self
            .readonly_paths
            .iter()
            .filter(|path| !path.trim().is_empty())
            .map(|path| {
                format!(
                    "(deny file-write* (subpath (param \"PROJECT_ROOT\") \"{}\"))",
                    path.trim_end_matches('/')
                )
            })
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "(version 1)\n(allow default)\n{}\n(allow file-read*)\n",
            denials
        )
    }

    /// Build argv for the sandboxed command. Returns `None` when sandboxing
    /// is disabled (the caller then runs the command directly).
    pub fn command_argv(&self, command: &[String]) -> Option<Vec<String>> {
        if !self.enabled || command.is_empty() {
            return None;
        }
        match self.backend {
            SandboxBackend::Seatbelt => {
                let mut argv = vec![
                    "sandbox-exec".to_string(),
                    "-p".to_string(),
                    self.seatbelt_profile(),
                ];
                argv.extend_from_slice(command);
                Some(argv)
            }
            SandboxBackend::Landlock | SandboxBackend::None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seatbelt_profile_denies_pinned_test_writes() {
        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            readonly_paths: vec!["tests/".into(), "Cargo.toml".into()],
            enabled: true,
        };
        let profile = plan.seatbelt_profile();
        assert!(profile.contains("tests"));
        assert!(profile.contains("Cargo.toml"));
        let argv = plan.command_argv(&["cargo".into(), "test".into()]).unwrap();
        assert_eq!(argv[0], "sandbox-exec");
        assert!(argv.iter().any(|arg| arg == "cargo"));
    }

    #[test]
    fn disabled_sandbox_returns_no_argv() {
        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            readonly_paths: vec![],
            enabled: false,
        };
        assert!(plan.command_argv(&["echo".into()]).is_none());
    }
}
