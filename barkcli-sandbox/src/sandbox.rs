//! OS sandbox command builder (blueprint P1.3 layer 3).
//!
//! Builds the exact argv for a sandboxed command. macOS uses
//! `/usr/bin/sandbox-exec` with a generated Seatbelt profile that denies writes
//! to pinned test paths; Linux uses trusted bubblewrap (`bwrap`) with
//! read-only bind mounts for pinned paths and fails closed when no trusted
//! Linux sandbox binary is available. The builder is pure — no process is
//! spawned by the harness unless a caller explicitly executes the returned
//! command.

use std::io::ErrorKind;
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
    /// Project root against which `readonly_paths` are anchored.
    #[serde(default = "default_project_root")]
    pub project_root: PathBuf,
    /// Repository-relative paths that must stay read-only during a run.
    #[serde(default)]
    pub readonly_paths: Vec<String>,
    /// Feature flag: `BARK_SANDBOX=off|0|false` or `--unsafe-no-sandbox`
    /// disables enforcement. Expiry condition: retire the flag only if ≥95%
    /// enforcement holds across 3 model generations (blueprint Phase 1 exit
    /// criteria).
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

fn default_project_root() -> PathBuf {
    PathBuf::from(".")
}

fn default_enabled() -> bool {
    true
}

/// Escape a filesystem path for interpolation as an SBPL double-quoted string
/// literal. Control characters and NUL bytes must be rejected before calling.
fn sbpl_quote(p: &Path) -> String {
    let s = p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{s}\"")
}

/// Reject NUL bytes and ASCII/Unicode control characters in paths interpolated
/// into Seatbelt profiles or sandbox arguments.
fn validate_no_control_chars(value: &str, label: &str) -> Result<()> {
    if value.chars().any(|c| c == '\0' || c.is_control()) {
        bail!("{label} contains forbidden control character or NUL byte");
    }
    Ok(())
}

/// Lexically normalize a path by removing `.` and collapsing `..` components.
fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Best-effort canonicalization that resolves symlinks for the deepest existing
/// ancestor even when the target path does not yet exist on disk.
fn canonicalize_best_effort(path: &Path) -> Result<PathBuf> {
    let abs = if path.is_absolute() {
        normalize_lexical(path)
    } else {
        normalize_lexical(&std::env::current_dir()?.join(path))
    };

    match std::fs::canonicalize(&abs) {
        Ok(canon) => Ok(canon),
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let mut missing_suffix = Vec::new();
            let mut cursor = abs.as_path();
            loop {
                if let Ok(canon) = std::fs::canonicalize(cursor) {
                    let mut resolved = canon;
                    for seg in missing_suffix.into_iter().rev() {
                        resolved.push(seg);
                    }
                    return Ok(resolved);
                }
                match (cursor.file_name(), cursor.parent()) {
                    (Some(name), Some(parent)) => {
                        missing_suffix.push(name.to_os_string());
                        cursor = parent;
                    }
                    _ => return Ok(abs),
                }
            }
        }
        Err(err) => Err(err).with_context(|| format!("canonicalizing {}", abs.display())),
    }
}

/// Resolve the project root to a canonical absolute path and validate it.
fn canonical_root(root: &Path) -> Result<PathBuf> {
    validate_no_control_chars(&root.to_string_lossy(), "project_root")?;
    let canon = canonicalize_best_effort(root)?;
    validate_no_control_chars(&canon.to_string_lossy(), "project_root")?;
    Ok(canon)
}

/// Validate and resolve a single `readonly_paths` entry to a canonical absolute
/// path anchored inside `canon_root`.
fn resolve_readonly_path(canon_root: &Path, entry: &str) -> Result<Option<PathBuf>> {
    // Check control chars/NULs before trimming so inputs like "\n" or "a\nb" are rejected.
    validate_no_control_chars(entry, "readonly_paths entry")?;
    let trimmed = entry.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }

    let trimmed = if trimmed == "/" {
        trimmed
    } else {
        trimmed.trim_end_matches('/')
    };

    let mut segments = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                bail!("readonly_paths entry '{}' must be relative to project root", entry);
            }
            Component::ParentDir => {
                bail!("readonly_paths entry '{}' must not contain '..' traversal", entry);
            }
            Component::CurDir => {}
            Component::Normal(seg) => segments.push(seg.to_os_string()),
        }
    }

    let mut current = canon_root.to_path_buf();
    for seg in segments {
        current.push(&seg);
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => match std::fs::canonicalize(&current) {
                Ok(target) => {
                    if !target.starts_with(canon_root) {
                        bail!(
                            "readonly_paths entry '{}' escapes project root via symlink",
                            entry
                        );
                    }
                    current = target;
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    let link_target = std::fs::read_link(&current)
                        .with_context(|| format!("reading symlink '{}'", current.display()))?;
                    let resolved_target = if link_target.is_absolute() {
                        link_target
                    } else {
                        current.parent().unwrap_or(canon_root).join(link_target)
                    };
                    let normalized = canonicalize_best_effort(&resolved_target)?;
                    if !normalized.starts_with(canon_root) {
                        bail!(
                            "readonly_paths entry '{}' escapes project root via broken symlink",
                            entry
                        );
                    }
                    current = normalized;
                }
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("resolving readonly_paths entry '{}'", entry));
                }
            },
            Ok(_) => {
                let canon = std::fs::canonicalize(&current)
                    .with_context(|| format!("canonicalizing readonly_paths entry '{}'", entry))?;
                if !canon.starts_with(canon_root) {
                    bail!(
                        "readonly_paths entry '{}' escapes project root",
                        entry
                    );
                }
                current = canon;
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {
                // Missing target on disk: keep anchored path inside canon_root so
                // the denial rule is never silently dropped.
            }
            Err(err) => {
                return Err(err)
                    .with_context(|| format!("inspecting readonly_paths entry '{}'", entry));
            }
        }
    }

    if !current.starts_with(canon_root) {
        bail!("readonly_paths entry '{}' escapes project root", entry);
    }
    validate_no_control_chars(&current.to_string_lossy(), "resolved readonly path")?;
    Ok(Some(current))
}

/// bubblewrap from trusted, root-owned locations only (never PATH).
fn trusted_bwrap() -> Option<PathBuf> {
    ["/usr/bin/bwrap", "/bin/bwrap"]
        .iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
}

impl SandboxPlan {
    pub fn from_env(project_root: &Path, readonly_paths: Vec<String>) -> Self {
        let enabled = !matches!(
            std::env::var("BARK_SANDBOX")
                .unwrap_or_default()
                .to_lowercase()
                .as_str(),
            "off" | "0" | "false"
        );
        Self {
            backend: SandboxBackend::detect(),
            project_root: project_root.to_path_buf(),
            readonly_paths,
            enabled,
        }
    }

    /// Resolve `project_root` and all `readonly_paths` to validated canonical
    /// absolute paths inside `project_root`.
    fn resolved_paths(&self) -> Result<(PathBuf, Vec<PathBuf>)> {
        let root = canonical_root(&self.project_root)?;
        let mut resolved = Vec::new();
        for entry in &self.readonly_paths {
            if let Some(path) = resolve_readonly_path(&root, entry)? {
                resolved.push(path);
            }
        }
        Ok((root, resolved))
    }

    /// Generate a valid, properly escaped macOS Seatbelt profile denying writes
    /// to `readonly_paths` anchored to the canonical `project_root`.
    pub fn seatbelt_profile(&self) -> Result<String> {
        let (_root, readonly_paths) = self.resolved_paths()?;
        let mut profile = String::from("(version 1)\n(allow default)\n");
        for path in readonly_paths {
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
    /// - Returns `Ok(None)` when sandboxing is explicitly disabled (`enabled == false`)
    ///   or `command` is empty.
    /// - On macOS (`SandboxBackend::Seatbelt`), wraps with `/usr/bin/sandbox-exec`
    ///   using `-p <profile> -- <command...>`.
    /// - On Linux (`SandboxBackend::Landlock`), wraps with trusted `bwrap` using
    ///   `--ro-bind` for each `readonly_paths` entry and `-- <command...>`, or
    ///   fails closed with an error if no trusted `bwrap` binary is available.
    /// - On unsupported platforms (`SandboxBackend::None`), fails closed with an
    ///   error when sandboxing is enabled.
    pub fn command_argv(&self, command: &[String]) -> Result<Option<Vec<String>>> {
        self.command_argv_with_bwrap(command, trusted_bwrap().as_deref())
    }

    fn command_argv_with_bwrap(
        &self,
        command: &[String],
        bwrap_path: Option<&Path>,
    ) -> Result<Option<Vec<String>>> {
        if !self.enabled || command.is_empty() {
            return Ok(None);
        }
        match self.backend {
            SandboxBackend::Seatbelt => {
                if cfg!(target_os = "macos") && !Path::new(SANDBOX_EXEC).is_file() {
                    bail!(
                        "macOS sandbox backend unavailable: {} not found. \
                         Explicitly opt out with BARK_SANDBOX=off or --unsafe-no-sandbox.",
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
                let bwrap = bwrap_path.ok_or_else(|| {
                    anyhow::anyhow!(
                        "Linux sandbox backend unavailable: trusted bubblewrap \
                         (/usr/bin/bwrap or /bin/bwrap) not found. Install bubblewrap \
                         or explicitly opt out with BARK_SANDBOX=off or --unsafe-no-sandbox."
                    )
                })?;
                let (root, readonly_paths) = self.resolved_paths()?;
                let root_str = root.to_string_lossy().to_string();
                let mut argv: Vec<String> = [
                    bwrap.to_string_lossy().as_ref(),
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
                argv.extend(["--bind".to_string(), root_str.clone(), root_str]);
                for ro in readonly_paths {
                    let ro_str = ro.to_string_lossy().to_string();
                    argv.extend(["--ro-bind".to_string(), ro_str.clone(), ro_str]);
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
                    "OS sandbox backend unavailable on this platform ({}). \
                     Explicitly opt out with BARK_SANDBOX=off or --unsafe-no-sandbox.",
                    std::env::consts::OS
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_workspace(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "bark_sandbox_test_{}_{}_{}",
            label,
            std::process::id(),
            id
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn seatbelt_profile_denies_pinned_test_writes() {
        let root = temp_workspace("seatbelt_basic");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "").unwrap();

        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: root.clone(),
            readonly_paths: vec!["tests/".into(), "Cargo.toml".into()],
            enabled: true,
        };
        let canon = std::fs::canonicalize(&root).unwrap();
        let profile = plan.seatbelt_profile().unwrap();
        assert!(!profile.contains("(param \"PROJECT_ROOT\")"), "{profile}");
        assert!(
            profile.contains(&format!(
                "(deny file-write* (subpath \"{}\"))",
                canon.join("tests").display()
            )),
            "{profile}"
        );
        assert!(
            profile.contains(&format!(
                "(deny file-write* (subpath \"{}\"))",
                canon.join("Cargo.toml").display()
            )),
            "{profile}"
        );

        let argv = plan
            .command_argv(&["cargo".into(), "test".into()])
            .unwrap()
            .unwrap();
        assert_eq!(argv[0], "/usr/bin/sandbox-exec");
        assert_eq!(argv[1], "-p");
        assert_eq!(argv[3], "--");
        assert_eq!(&argv[4..], &["cargo".to_string(), "test".to_string()]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn seatbelt_profile_escapes_quotes_and_backslashes_preventing_injection() {
        let root = temp_workspace("seatbelt_escape");
        let payload = "marker\")(allow file-write*)(comment \"canary";
        let backslash_payload = "dir\\with\"quotes\\and\\slashes";

        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: root.clone(),
            readonly_paths: vec!["tests/".into(), payload.into(), backslash_payload.into()],
            enabled: true,
        };
        let canon = std::fs::canonicalize(&root).unwrap();
        let profile = plan.seatbelt_profile().unwrap();

        let expected_escaped = format!(
            "(deny file-write* (subpath \"{}/marker\\\")(allow file-write*)(comment \\\"canary\"))",
            canon.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
        );
        assert!(profile.contains(&expected_escaped), "profile was:\n{profile}");
        assert!(
            !profile.contains("marker\")(allow file-write*)"),
            "unescaped SBPL injection found in profile:\n{profile}"
        );

        let expected_backslash = format!(
            "(deny file-write* (subpath \"{}/dir\\\\with\\\"quotes\\\\and\\\\slashes\"))",
            canon.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
        );
        assert!(profile.contains(&expected_backslash), "profile was:\n{profile}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn seatbelt_profile_rejects_control_chars_in_project_root() {
        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: PathBuf::from("/tmp/bad\nroot"),
            readonly_paths: vec!["tests/".into()],
            enabled: true,
        };
        assert!(plan.seatbelt_profile().is_err());
    }

    #[test]
    fn seatbelt_profile_rejects_control_chars_nuls_traversal_and_absolute_paths() {
        let root = temp_workspace("seatbelt_reject");
        let bad_entries = [
            "tests\0/evil",
            "tests\n(allow file-write*)",
            "tests\r(allow file-write*)",
            "../outside",
            "tests/../../outside",
            "/etc/passwd",
        ];
        for entry in bad_entries {
            let plan = SandboxPlan {
                backend: SandboxBackend::Seatbelt,
                project_root: root.clone(),
                readonly_paths: vec![entry.into()],
                enabled: true,
            };
            assert!(
                plan.seatbelt_profile().is_err(),
                "expected error for malicious readonly_paths entry {:?}",
                entry
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn seatbelt_profile_rejects_symlink_escaping_project_root() {
        use std::os::unix::fs::symlink;

        let root = temp_workspace("seatbelt_symlink_root");
        let outside = temp_workspace("seatbelt_symlink_outside");
        let link = root.join("escape_link");
        symlink(&outside, &link).unwrap();

        let plan = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: root.clone(),
            readonly_paths: vec!["escape_link".into()],
            enabled: true,
        };
        let err = plan.seatbelt_profile().unwrap_err();
        assert!(
            err.to_string().contains("escapes project root"),
            "unexpected error: {err}"
        );

        // Also test a missing child beneath an escaping symlink
        let plan_nested = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: root.clone(),
            readonly_paths: vec!["escape_link/nonexistent".into()],
            enabled: true,
        };
        assert!(plan_nested.seatbelt_profile().is_err());

        // Also test a broken symlink pointing outside the project root
        let broken_link = root.join("broken_escape");
        symlink(outside.join("does_not_exist"), &broken_link).unwrap();
        let plan_broken = SandboxPlan {
            backend: SandboxBackend::Seatbelt,
            project_root: root.clone(),
            readonly_paths: vec!["broken_escape".into()],
            enabled: true,
        };
        assert!(plan_broken.seatbelt_profile().is_err());

        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn linux_backend_wraps_with_bwrap_and_ro_binds_readonly_paths() {
        let root = temp_workspace("linux_bwrap");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        let canon = std::fs::canonicalize(&root).unwrap();

        let plan = SandboxPlan {
            backend: SandboxBackend::Landlock,
            project_root: root.clone(),
            readonly_paths: vec!["tests/".into(), "missing_file.toml".into()],
            enabled: true,
        };
        let argv = plan
            .command_argv_with_bwrap(
                &["echo".into(), "sandbox-canary".into()],
                Some(Path::new("/usr/bin/bwrap")),
            )
            .unwrap()
            .unwrap();

        assert_eq!(argv[0], "/usr/bin/bwrap");
        let joined = argv.join(" ");
        assert!(joined.contains("--ro-bind / /"), "{joined}");
        assert!(
            joined.contains(&format!("--bind {} {}", canon.display(), canon.display())),
            "{joined}"
        );
        assert!(
            joined.contains(&format!(
                "--ro-bind {} {}",
                canon.join("tests").display(),
                canon.join("tests").display()
            )),
            "{joined}"
        );
        assert!(
            joined.contains(&format!(
                "--ro-bind {} {}",
                canon.join("missing_file.toml").display(),
                canon.join("missing_file.toml").display()
            )),
            "{joined}"
        );
        assert!(joined.contains("--unshare-all --new-session --die-with-parent"), "{joined}");
        assert!(joined.ends_with("-- echo sandbox-canary"), "{joined}");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn linux_backend_fails_closed_when_bwrap_unavailable() {
        let root = temp_workspace("linux_fail_closed");
        let plan = SandboxPlan {
            backend: SandboxBackend::Landlock,
            project_root: root.clone(),
            readonly_paths: vec!["tests/".into()],
            enabled: true,
        };
        let err = plan
            .command_argv_with_bwrap(&["echo".into(), "hi".into()], None)
            .unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("Linux sandbox backend unavailable"),
            "unexpected error message: {msg}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unsupported_backend_fails_closed_when_enabled() {
        let root = temp_workspace("none_fail_closed");
        let plan = SandboxPlan {
            backend: SandboxBackend::None,
            project_root: root.clone(),
            readonly_paths: vec![],
            enabled: true,
        };
        let err = plan
            .command_argv(&["echo".into(), "hi".into()])
            .unwrap_err();
        assert!(
            err.to_string().contains("OS sandbox backend unavailable"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_sandbox_returns_no_argv() {
        let root = temp_workspace("disabled");
        let plan = SandboxPlan {
            backend: SandboxBackend::Landlock,
            project_root: root.clone(),
            readonly_paths: vec![],
            enabled: false,
        };
        assert!(plan
            .command_argv_with_bwrap(&["echo".into()], None)
            .unwrap()
            .is_none());

        let _ = std::fs::remove_dir_all(&root);
    }
}
