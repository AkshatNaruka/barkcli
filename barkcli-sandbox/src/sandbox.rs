//! OS sandbox command builder (blueprint P1.3 layer 3).
//!
//! Builds the exact argv for a sandboxed command. macOS uses
//! `/usr/bin/sandbox-exec` with a generated Seatbelt profile that denies writes
//! to pinned read-only paths; Linux uses bubblewrap (`bwrap`) from a trusted
//! system path with `--ro-bind` overlays for `readonly_paths`, or fails closed
//! if no trusted OS sandbox binary is available. The builder is pure — no
//! process is spawned by the harness unless a caller explicitly executes the
//! returned command.

use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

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
    /// Project root used to anchor and canonicalize `readonly_paths`.
    #[serde(default = "default_project_root")]
    pub project_root: PathBuf,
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

fn default_project_root() -> PathBuf {
    PathBuf::from(".")
}

/// Escape a path as an SBPL double-quoted string literal, matching
/// `barkcli-runtime/src/sandbox.rs`.
fn sbpl_quote(p: &Path) -> String {
    let s = p
        .to_string_lossy()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    format!("\"{s}\"")
}

/// Bubblewrap from trusted, root-owned locations only (never `PATH`).
fn trusted_bwrap() -> Option<PathBuf> {
    ["/usr/bin/bwrap", "/bin/bwrap"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

/// Canonicalize an existing path, or for a non-existent path canonicalize its
/// deepest existing ancestor and re-append the remaining components.
/// Rejects broken/dangling symlinks so they cannot hide an escaping target.
fn canonicalize_or_resolve(path: &Path) -> Result<PathBuf> {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return Ok(canon);
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .context("reading current directory for sandbox path resolution")?
            .join(path)
    };

    let mut tail = Vec::new();
    let mut cur = abs.as_path();
    loop {
        match std::fs::symlink_metadata(cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    let canon = std::fs::canonicalize(cur).with_context(|| {
                        format!(
                            "readonly path traverses broken or unreadable symlink '{}'",
                            cur.display()
                        )
                    })?;
                    let mut resolved = canon;
                    for comp in tail.into_iter().rev() {
                        resolved.push(comp);
                    }
                    return Ok(resolved);
                }
                let mut resolved = std::fs::canonicalize(cur).with_context(|| {
                    format!("canonicalizing ancestor '{}'", cur.display())
                })?;
                for comp in tail.into_iter().rev() {
                    resolved.push(comp);
                }
                return Ok(resolved);
            }
            Err(_) => {
                let Some(name) = cur.file_name() else {
                    // Reached filesystem root without finding an existing entry.
                    let mut resolved = cur.to_path_buf();
                    for comp in tail.into_iter().rev() {
                        resolved.push(comp);
                    }
                    return Ok(resolved);
                };
                tail.push(name.to_os_string());
                cur = match cur.parent() {
                    Some(parent) => parent,
                    None => bail!("unable to resolve sandbox path '{}'", path.display()),
                };
            }
        }
    }
}

/// Resolve a repository-relative `readonly_paths` entry to a canonical absolute
/// path guaranteed to stay within `canonical_root`.
fn resolve_readonly_path(canonical_root: &Path, entry: &str) -> Result<PathBuf> {
    if entry.contains('\0') {
        bail!("readonly_paths entry contains a NUL byte");
    }

    let mut rel = PathBuf::new();
    for component in Path::new(entry).components() {
        match component {
            Component::Normal(part) => rel.push(part),
            Component::CurDir => {}
            Component::ParentDir => {
                bail!(
                    "readonly_paths entry '{}' must not contain '..' path traversal",
                    entry
                );
            }
            Component::RootDir | Component::Prefix(_) => {
                bail!(
                    "readonly_paths entry '{}' must be relative to the project root",
                    entry
                );
            }
        }
    }

    let candidate = if rel.as_os_str().is_empty() {
        canonical_root.to_path_buf()
    } else {
        canonical_root.join(&rel)
    };

    let resolved = canonicalize_or_resolve(&candidate)?;
    if !resolved.starts_with(canonical_root) {
        bail!(
            "readonly_paths entry '{}' resolves to '{}' outside project root '{}'",
            entry,
            resolved.display(),
            canonical_root.display()
        );
    }
    Ok(resolved)
}

impl SandboxPlan {
    pub fn from_env(project_root: impl Into<PathBuf>, readonly_paths: Vec<String>) -> Self {
        let enabled = !matches!(
            std::env::var("BARK_SANDBOX")
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "off" | "0" | "false"
        );
        Self {
            backend: SandboxBackend::detect(),
            project_root: project_root.into(),
            readonly_paths,
            enabled,
        }
    }

    fn canonical_project_root(&self) -> Result<PathBuf> {
        canonicalize_or_resolve(&self.project_root)
    }

    /// Resolve every non-empty `readonly_paths` entry to a canonical absolute
    /// path inside `self.project_root`.
    pub fn resolved_readonly_paths(&self) -> Result<Vec<PathBuf>> {
        let root = self.canonical_project_root()?;
        self.readonly_paths
            .iter()
            .filter(|path| !path.trim().is_empty())
            .map(|entry| resolve_readonly_path(&root, entry))
            .collect()
    }

    /// Generate a valid Seatbelt profile denying writes to `readonly_paths`.
    pub fn seatbelt_profile(&self) -> Result<String> {
        let mut profile = String::from("(version 1)\n(allow default)\n");
        for path in self.resolved_readonly_paths()? {
            profile.push_str(&format!(
                "(deny file-write* (subpath {}))\n",
                sbpl_quote(&path)
            ));
        }
        profile.push_str("(allow file-read*)\n");
        Ok(profile)
    }

    /// Build argv for the sandboxed command.
    ///
    /// Returns `Ok(None)` only when sandboxing is explicitly disabled
    /// (`!self.enabled`) or `command` is empty. Returns `Err(...)` when
    /// sandboxing is enabled but cannot be enforced safely on this host or
    /// when a `readonly_paths` entry is invalid.
    pub fn command_argv(&self, command: &[String]) -> Result<Option<Vec<String>>> {
        self.command_argv_with_bwrap(command, trusted_bwrap().as_deref())
    }

    fn command_argv_with_bwrap(
        &self,
        command: &[String],
        bwrap: Option<&Path>,
    ) -> Result<Option<Vec<String>>> {
        if !self.enabled || command.is_empty() {
            return Ok(None);
        }
        match self.backend {
            SandboxBackend::Seatbelt => {
                if cfg!(target_os = "macos") && !Path::new(SANDBOX_EXEC).is_file() {
                    bail!(
                        "macOS sandbox unavailable: '{}' not found (set BARK_SANDBOX=off to disable)",
                        SANDBOX_EXEC
                    );
                }
                let profile = self.seatbelt_profile()?;
                let mut argv = vec![
                    SANDBOX_EXEC.to_string(),
                    "-p".to_string(),
                    profile,
                    "--".to_string(),
                ];
                argv.extend_from_slice(command);
                Ok(Some(argv))
            }
            SandboxBackend::Landlock => {
                let Some(bwrap_bin) = bwrap else {
                    bail!(
                        "Linux sandbox unavailable: trusted bubblewrap binary (/usr/bin/bwrap or /bin/bwrap) not found (set BARK_SANDBOX=off to disable)"
                    );
                };
                let root = self.canonical_project_root()?;
                let readonly = self.resolved_readonly_paths()?;
                let mut argv: Vec<String> = [
                    bwrap_bin.to_string_lossy().as_ref(),
                    "--ro-bind",
                    "/",
                    "/",
                    "--dev",
                    "/dev",
                    "--proc",
                    "/proc",
                    "--tmpfs",
                    "/tmp",
                    "--tmpfs",
                    "/run",
                    "--tmpfs",
                    "/var/run",
                ]
                .iter()
                .map(|s| s.to_string())
                .collect();

                let root_str = root.to_string_lossy().to_string();
                argv.extend(["--bind".to_string(), root_str.clone(), root_str]);

                for path in readonly {
                    let p = path.to_string_lossy().to_string();
                    argv.extend(["--ro-bind".to_string(), p.clone(), p]);
                }

                argv.extend([
                    "--unshare-all".to_string(),
                    "--new-session".to_string(),
                    "--die-with-parent".to_string(),
                    "--".to_string(),
                ]);
                argv.extend_from_slice(command);
                Ok(Some(argv))
            }
            SandboxBackend::None => {
                bail!(
                    "OS sandbox unavailable on platform '{}' (set BARK_SANDBOX=off to disable)",
                    std::env::consts::OS
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let n = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "bark_sandbox_test_{}_{}_{}",
                label,
                std::process::id(),
                n
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn seatbelt_profile_denies_pinned_test_writes() {
        let dir = TestDir::new("seatbelt_basic");
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "").unwrap();

        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: dir.path().to_path_buf(),
            readonly_paths: vec!["tests/".into(), "Cargo.toml".into()],
            enabled: true,
        };
        let canon_root = std::fs::canonicalize(dir.path()).unwrap();
        let profile = plan.seatbelt_profile().unwrap();
        assert!(
            !profile.contains("(param \"PROJECT_ROOT\")"),
            "must not emit invalid two-argument subpath: {profile}"
        );
        assert!(
            profile.contains(&format!(
                "(deny file-write* (subpath {}))",
                sbpl_quote(&canon_root.join("tests"))
            )),
            "missing tests denial: {profile}"
        );
        assert!(
            profile.contains(&format!(
                "(deny file-write* (subpath {}))",
                sbpl_quote(&canon_root.join("Cargo.toml"))
            )),
            "missing Cargo.toml denial: {profile}"
        );

        let argv = plan
            .command_argv(&["cargo".into(), "test".into(), "-p".into(), "core".into()])
            .unwrap()
            .unwrap();
        assert_eq!(argv[0], "/usr/bin/sandbox-exec");
        assert_eq!(argv[1], "-p");
        assert_eq!(argv[2], profile);
        assert_eq!(argv[3], "--");
        assert_eq!(&argv[4..], &["cargo", "test", "-p", "core"]);
    }

    #[test]
    fn seatbelt_profile_escapes_quotes_and_backslashes_and_keeps_missing_targets() {
        let dir = TestDir::new("seatbelt_escape");
        let injection = r#"marker")(allow file-write*)(comment "canary"#;
        let backslash_path = r#"dir\with\slashes"#;
        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: dir.path().to_path_buf(),
            readonly_paths: vec![injection.into(), backslash_path.into()],
            enabled: true,
        };
        let canon_root = std::fs::canonicalize(dir.path()).unwrap();
        let profile = plan.seatbelt_profile().unwrap();

        let expected_injection = format!(
            "(deny file-write* (subpath {}))",
            sbpl_quote(&canon_root.join(injection))
        );
        assert!(
            profile.contains(&expected_injection),
            "escaped injection rule missing:\nexpected: {expected_injection}\nprofile:\n{profile}"
        );
        assert!(
            profile.contains(r#"marker\")(allow file-write*)(comment \"canary"#),
            "quotes must be escaped in SBPL: {profile}"
        );
        assert!(
            profile.contains(r#"dir\\with\\slashes"#),
            "backslashes must be escaped in SBPL: {profile}"
        );
    }

    #[test]
    fn rejects_traversal_nul_and_absolute_readonly_paths() {
        let dir = TestDir::new("reject_invalid");
        for bad in ["../outside", "tests/../../escape", "/etc/passwd", "a\0b"] {
            let plan = SandboxPlan {
                backend: SandboxBackend::Seatbelt,
                project_root: dir.path().to_path_buf(),
                readonly_paths: vec![bad.into()],
                enabled: true,
            };
            assert!(
                plan.seatbelt_profile().is_err(),
                "expected error for invalid readonly_paths entry {:?}",
                bad
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_escaping_project_root_and_dangling_symlinks() {
        use std::os::unix::fs::symlink;

        let dir = TestDir::new("symlink_root");
        let outside = TestDir::new("symlink_outside");
        symlink(outside.path(), dir.path().join("escape_link")).unwrap();
        symlink(
            outside.path().join("does_not_exist"),
            dir.path().join("dangling_link"),
        )
        .unwrap();

        for bad in ["escape_link", "escape_link/nested_missing", "dangling_link"] {
            let plan = SandboxPlan {
                backend: SandboxBackend::Seatbelt,
                project_root: dir.path().to_path_buf(),
                readonly_paths: vec![bad.into()],
                enabled: true,
            };
            assert!(
                plan.seatbelt_profile().is_err(),
                "expected symlink escape/dangling rejection for {:?}",
                bad
            );
        }
    }

    #[test]
    fn linux_backend_wraps_with_bwrap_or_fails_closed() {
        let dir = TestDir::new("linux_bwrap");
        std::fs::create_dir_all(dir.path().join("tests")).unwrap();
        let canon_root = std::fs::canonicalize(dir.path()).unwrap();

        let plan = SandboxPlan {
            backend: SandboxBackend::Landlock,
            project_root: dir.path().to_path_buf(),
            readonly_paths: vec!["tests/".into(), "missing_file.toml".into()],
            enabled: true,
        };

        // With trusted bwrap available: wraps with --ro-bind for readonly_paths and -- before command.
        let argv = plan
            .command_argv_with_bwrap(
                &["echo".into(), "-n".into(), "sandbox-canary".into()],
                Some(Path::new("/usr/bin/bwrap")),
            )
            .unwrap()
            .unwrap();
        assert_eq!(argv[0], "/usr/bin/bwrap");
        let joined = argv.join(" ");
        assert!(joined.contains("--ro-bind / /"), "{joined}");
        assert!(
            joined.contains(&format!(
                "--bind {} {}",
                canon_root.display(),
                canon_root.display()
            )),
            "{joined}"
        );
        let tests_path = canon_root.join("tests");
        assert!(
            joined.contains(&format!(
                "--ro-bind {} {}",
                tests_path.display(),
                tests_path.display()
            )),
            "{joined}"
        );
        let missing_path = canon_root.join("missing_file.toml");
        assert!(
            joined.contains(&format!(
                "--ro-bind {} {}",
                missing_path.display(),
                missing_path.display()
            )),
            "{joined}"
        );
        assert!(
            joined.ends_with("-- echo -n sandbox-canary"),
            "must separate command with --: {joined}"
        );

        // Without bwrap: must fail closed with an explicit error rather than Ok(None).
        let err = plan
            .command_argv_with_bwrap(&["echo".into(), "hi".into()], None)
            .expect_err("missing bwrap must fail closed");
        assert!(
            err.to_string().contains("bubblewrap"),
            "unexpected error: {err}"
        );

        // Host-detected command_argv must never silently return Ok(None) when enabled.
        match plan.command_argv(&["echo".into(), "sandbox-canary".into()]) {
            Ok(Some(v)) => assert!(v[0].ends_with("/bwrap"), "unexpected wrapper: {:?}", v),
            Ok(None) => panic!("Linux sandbox must not silently disable when enabled=true"),
            Err(e) => assert!(e.to_string().contains("bubblewrap"), "unexpected error: {e}"),
        }
    }

    #[test]
    fn none_backend_fails_closed_when_enabled() {
        let dir = TestDir::new("none_backend");
        let plan = SandboxPlan {
            backend: SandboxBackend::None,
            project_root: dir.path().to_path_buf(),
            readonly_paths: vec![],
            enabled: true,
        };
        assert!(plan.command_argv(&["echo".into()]).is_err());
    }

    #[test]
    fn disabled_sandbox_returns_no_argv() {
        let dir = TestDir::new("disabled");
        for backend in [
            SandboxBackend::Seatbelt,
            SandboxBackend::Landlock,
            SandboxBackend::None,
        ] {
            let plan = SandboxPlan {
                backend,
                project_root: dir.path().to_path_buf(),
                readonly_paths: vec![],
                enabled: false,
            };
            assert!(plan.command_argv(&["echo".into()]).unwrap().is_none());
        }
    }
}
