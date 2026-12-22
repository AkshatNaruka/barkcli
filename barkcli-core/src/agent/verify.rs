use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::util::exec::{exec_with_deadline, ExecOptions, ExecOutcome};

/// Default per-step verification timeout (10 minutes).
pub const DEFAULT_VERIFY_TIMEOUT_SECS: u64 = 600;

/// One verification step: a named command to run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyStep {
    pub name: String,
    pub cmd: Vec<String>,
    /// When true, a missing binary (`NotFound`) marks the step as skipped
    /// instead of failing verification with `tool_missing`.
    #[serde(default)]
    pub optional: bool,
    /// Optional per-step timeout override in seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u64>,
}

impl VerifyStep {
    pub fn new(name: impl Into<String>, cmd: Vec<String>) -> Self {
        Self {
            name: name.into(),
            cmd,
            optional: false,
            timeout_secs: None,
        }
    }
}

/// Per-board verification profile: how this repo validates work (P5).
/// Stored at `.board/verify.json`. Agents must never guess — read this.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifyProfile {
    #[serde(default)]
    pub steps: Vec<VerifyStep>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepResult {
    pub name: String,
    pub cmd: Vec<String>,
    pub success: bool,
    pub duration_ms: u64,
    /// Last ~30 lines of combined output.
    pub tail: Vec<String>,
    /// Skipped only when `step.optional` is true and the tool is absent.
    pub skipped: bool,
    #[serde(default)]
    pub tool_missing: bool,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub zero_tests_ran: bool,
}

/// Detect test runner outputs that succeeded only because zero tests executed.
///
/// Handles multi-target outputs (such as Cargo workspaces or Go packages) so a
/// run with e.g. `running 5 tests` in one target and `running 0 tests` in
/// doctests is NOT falsely flagged as zero-tests-ran.
pub fn detect_zero_tests_ran(output: &str) -> bool {
    let mut saw_cargo_zero = false;
    let mut saw_cargo_nonzero = false;
    let mut saw_go_no_tests = false;
    let mut saw_go_pass = false;

    for raw in output.lines() {
        let line = raw.trim();
        let lower = line.to_ascii_lowercase();

        // pytest: "no tests ran in 0.01s" / "collected 0 items"
        if lower.contains("no tests ran") || lower.contains("collected 0 items") {
            return true;
        }
        // jest / vitest
        if line.contains("No tests found")
            || lower.contains("no test files found")
            || lower.contains("0 passed, 0 total")
        {
            return true;
        }

        // cargo test: "running N test(s)"
        if let Some(rest) = lower.strip_prefix("running ") {
            if let Some(count_str) = rest.split_whitespace().next() {
                if let Ok(count) = count_str.parse::<u64>() {
                    if rest.contains(" test") {
                        if count == 0 {
                            saw_cargo_zero = true;
                        } else {
                            saw_cargo_nonzero = true;
                        }
                    }
                }
            }
        }

        // go test
        if line.contains("[no test files]") {
            saw_go_no_tests = true;
        }
        if line.starts_with("ok ") || line.starts_with("ok\t") || line.starts_with("--- PASS:") {
            saw_go_pass = true;
        }
    }

    if saw_cargo_zero && !saw_cargo_nonzero {
        return true;
    }
    if saw_go_no_tests && !saw_go_pass {
        return true;
    }
    false
}

pub fn verify_path() -> Result<PathBuf> {
    let board_dir = crate::storage::board_dir::find_board_dir()?;
    Ok(board_dir.join("verify.json"))
}

pub fn load_profile() -> Result<VerifyProfile> {
    let path = verify_path()?;
    if !path.exists() {
        return Ok(detect_profile()?);
    }
    let json = std::fs::read_to_string(&path).context("Failed to read verify.json")?;
    Ok(serde_json::from_str(&json)?)
}

/// Load the workspace verification profile relative to an explicit project `root`,
/// falling back to project-marker detection when `.board/verify.json` is absent.
pub fn load_profile_in(root: &Path) -> Result<VerifyProfile> {
    let path = root.join(".board").join("verify.json");
    if !path.exists() {
        return Ok(detect_profile_in(root));
    }
    let json = std::fs::read_to_string(&path).context("Failed to read verify.json")?;
    Ok(serde_json::from_str(&json)?)
}

pub fn save_profile(profile: &VerifyProfile) -> Result<()> {
    let path = verify_path()?;
    let json = serde_json::to_string_pretty(profile)?;
    std::fs::write(&path, json).context("Failed to write verify.json")?;
    Ok(())
}

/// Detect a sensible profile from project files (used when verify.json is absent).
pub fn detect_profile() -> Result<VerifyProfile> {
    let root = crate::storage::board_dir::find_project_root()?;
    Ok(detect_profile_in(&root))
}

pub fn detect_profile_in(root: &Path) -> VerifyProfile {
    let mut steps = Vec::new();
    if root.join("Cargo.toml").exists() {
        steps.push(VerifyStep::new(
            "test",
            vec!["cargo".into(), "test".into(), "--quiet".into()],
        ));
        steps.push(VerifyStep::new(
            "clippy",
            vec![
                "cargo".into(),
                "clippy".into(),
                "--quiet".into(),
                "--".into(),
                "-D".into(),
                "warnings".into(),
            ],
        ));
    } else if root.join("package.json").exists() {
        steps.push(VerifyStep::new(
            "test",
            vec!["npm".into(), "test".into(), "--silent".into()],
        ));
        steps.push(VerifyStep::new(
            "build",
            vec!["npm".into(), "run".into(), "build".into()],
        ));
    } else if root.join("pyproject.toml").exists() || root.join("setup.py").exists() {
        steps.push(VerifyStep::new(
            "test",
            vec!["pytest".into(), "-q".into()],
        ));
    } else if root.join("go.mod").exists() {
        steps.push(VerifyStep::new(
            "test",
            vec!["go".into(), "test".into(), "./...".into()],
        ));
    }
    VerifyProfile { steps }
}

/// Run the profile in `cwd`, capturing structured results with deadline enforcement.
pub fn run_profile(profile: &VerifyProfile, cwd: &Path) -> Vec<StepResult> {
    run_profile_with_timeout(profile, cwd, DEFAULT_VERIFY_TIMEOUT_SECS)
}

/// Run the profile in `cwd` with a default timeout (overridden by `step.timeout_secs`).
pub fn run_profile_with_timeout(
    profile: &VerifyProfile,
    cwd: &Path,
    default_timeout_secs: u64,
) -> Vec<StepResult> {
    profile
        .steps
        .iter()
        .map(|step| {
            let (cmd, args) = match step.cmd.split_first() {
                Some((c, a)) => (c.clone(), a.to_vec()),
                None => {
                    return StepResult {
                        name: step.name.clone(),
                        cmd: step.cmd.clone(),
                        success: false,
                        duration_ms: 0,
                        tail: vec!["empty command".to_string()],
                        skipped: false,
                        tool_missing: false,
                        timed_out: false,
                        zero_tests_ran: false,
                    }
                }
            };
            let timeout_secs = step.timeout_secs.unwrap_or(default_timeout_secs).max(1);
            let opts = ExecOptions::new(cwd, Duration::from_secs(timeout_secs));
            let res = exec_with_deadline(&cmd, &args, &opts);
            match res.outcome {
                ExecOutcome::Exited { success, .. } => {
                    let zero_tests_ran =
                        success && detect_zero_tests_ran(&res.combined_output());
                    StepResult {
                        name: step.name.clone(),
                        cmd: step.cmd.clone(),
                        success,
                        duration_ms: res.duration_ms,
                        tail: res.combined_tail(30),
                        skipped: false,
                        tool_missing: false,
                        timed_out: false,
                        zero_tests_ran,
                    }
                }
                ExecOutcome::ToolMissing(msg) => StepResult {
                    name: step.name.clone(),
                    cmd: step.cmd.clone(),
                    success: false,
                    duration_ms: res.duration_ms,
                    tail: vec![if step.optional {
                        format!("skipped (optional tool missing): {}", msg)
                    } else {
                        format!("tool missing: {}", msg)
                    }],
                    skipped: step.optional,
                    tool_missing: true,
                    timed_out: false,
                    zero_tests_ran: false,
                },
                ExecOutcome::TimedOut => {
                    let mut tail = res.combined_tail(29);
                    tail.push(format!("step timed out after {}s", timeout_secs));
                    StepResult {
                        name: step.name.clone(),
                        cmd: step.cmd.clone(),
                        success: false,
                        duration_ms: res.duration_ms,
                        tail,
                        skipped: false,
                        tool_missing: false,
                        timed_out: true,
                        zero_tests_ran: false,
                    }
                }
                ExecOutcome::SpawnError(msg) => StepResult {
                    name: step.name.clone(),
                    cmd: step.cmd.clone(),
                    success: false,
                    duration_ms: res.duration_ms,
                    tail: vec![format!("failed to run: {}", msg)],
                    skipped: false,
                    tool_missing: false,
                    timed_out: false,
                    zero_tests_ran: false,
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_cargo_profile() {
        let dir = std::env::temp_dir().join(format!("bark-verify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
        let profile = detect_profile_in(&dir);
        assert!(profile.steps.iter().any(|s| s.name == "test"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_run_empty_profile() {
        let profile = VerifyProfile { steps: vec![] };
        let results = run_profile(&profile, &std::env::temp_dir());
        assert!(results.is_empty());
    }

    #[test]
    fn missing_required_tool_fails_and_is_not_skipped() {
        let profile = VerifyProfile {
            steps: vec![VerifyStep::new(
                "missing",
                vec!["barkcli_nonexistent_tool_verify_999".into()],
            )],
        };
        let results = run_profile(&profile, &std::env::temp_dir());
        assert_eq!(results.len(), 1);
        assert!(!results[0].success);
        assert!(!results[0].skipped);
        assert!(results[0].tool_missing);
    }

    #[test]
    fn missing_optional_tool_is_skipped() {
        let mut step = VerifyStep::new(
            "opt-lint",
            vec!["barkcli_nonexistent_tool_verify_999".into()],
        );
        step.optional = true;
        let profile = VerifyProfile { steps: vec![step] };
        let results = run_profile(&profile, &std::env::temp_dir());
        assert_eq!(results.len(), 1);
        assert!(!results[0].success);
        assert!(results[0].skipped);
        assert!(results[0].tool_missing);
    }

    #[test]
    fn detects_zero_tests_ran_across_runners() {
        assert!(detect_zero_tests_ran("running 0 tests\n\ntest result: ok. 0 passed; 0 failed"));
        assert!(!detect_zero_tests_ran(
            "running 5 tests\n...\nDoc-tests foo\nrunning 0 tests\n"
        ));
        assert!(detect_zero_tests_ran("no tests ran in 0.02s"));
        assert!(detect_zero_tests_ran("No tests found, exiting with code 0"));
        assert!(detect_zero_tests_ran("?   \tgithub.com/org/pkg\t[no test files]"));
        assert!(!detect_zero_tests_ran(
            "ok  \tgithub.com/org/a\t0.01s\n?   \tgithub.com/org/b\t[no test files]"
        ));
    }
}
