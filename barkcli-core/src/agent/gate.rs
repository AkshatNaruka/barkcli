//! Gate v2: multi-step verification with caching, retry, deadlines, and structured verdicts.
//!
//! The gate is the acceptance contract for a worktree: `VerifyProfile` steps
//! run in a worktree cwd under [`crate::util::exec::exec_with_deadline`]; a
//! SHA-256 content-hashed cache avoids re-running when inputs are unchanged;
//! a flaky step retries once; per-step tails and typed reason codes are
//! recorded as evidence.
//!
//! Invariants:
//! - Empty profile or all-skipped steps NEVER pass (`V0Unverified`).
//! - Missing required binaries fail with `GateReasonCode::ToolMissing` unless
//!   `step.optional == true`.
//! - Every step runs under a process-group deadline (`timeout_secs`).
//! - Test runners that report zero executed tests cap at `V1Built` and do not
//!   pass (`GateReasonCode::NoTestsRan`).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::agent::verify::{
    detect_profile_in, detect_zero_tests_ran, VerifyProfile, VerifyStep,
};
use crate::util::exec::{exec_with_deadline, ExecOptions, ExecOutcome};

/// Verification tier achieved by a gate run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VerificationLevel {
    /// Nothing was verified (empty profile, missing required tool, timeout, or step failure).
    #[default]
    V0Unverified,
    /// Build/lint succeeded, or a test runner executed zero tests.
    V1Built,
    /// Test suite executed at least one test and all required steps passed.
    V2Tested,
    /// Tested plus independent review / provenance checks.
    V3Proven,
}

/// Structured reason code explaining a [`GateVerdict`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GateReasonCode {
    #[default]
    Passed,
    Cached,
    EmptyProfile,
    NoTestsRan,
    ToolMissing,
    TimedOut,
    StepFailed,
}

/// Gate outcome for one run/check.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateVerdict {
    pub passed: bool,
    pub steps: Vec<StepEvidence>,
    pub head_sha: String,
    pub target_head: String,
    pub cached: bool,
    pub duration_ms: u64,
    pub summary: String,
    #[serde(default)]
    pub level: VerificationLevel,
    #[serde(default)]
    pub reason: GateReasonCode,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StepEvidence {
    pub name: String,
    pub cmd: Vec<String>,
    pub success: bool,
    pub skipped: bool,
    pub attempts: u32,
    pub duration_ms: u64,
    pub tail: Vec<String>,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub tool_missing: bool,
    #[serde(default)]
    pub timed_out: bool,
    #[serde(default)]
    pub zero_tests_ran: bool,
    /// Exit code of the final attempt, when the process exited.
    #[serde(default)]
    pub exit_code: Option<i32>,
    /// Full (bounded) combined output of the final attempt. In-memory only:
    /// callers write it to their own logs; never serialized into evidence.
    #[serde(skip)]
    pub output: String,
    /// Why the command could not be started (missing tool, spawn error).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_error: Option<String>,
}

/// Gate configuration (stored at `.board/gate.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GateConfig {
    #[serde(default)]
    pub retry_flaky: u32,
    #[serde(default = "default_true")]
    pub cache_enabled: bool,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            retry_flaky: 1,
            cache_enabled: true,
            timeout_secs: 600,
        }
    }
}

fn default_true() -> bool {
    true
}
fn default_timeout_secs() -> u64 {
    600
}

pub fn gate_path() -> Result<PathBuf> {
    let board_dir = crate::storage::board_dir::find_board_dir()?;
    Ok(board_dir.join("gate.json"))
}

pub fn load_gate_config() -> GateConfig {
    gate_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// `timeout_secs` from `.board/gate.json` only when the user set it (the
/// serde default does not count).
pub fn explicit_timeout_secs() -> Option<u64> {
    gate_path().ok().and_then(|p| explicit_timeout_secs_at(&p))
}

pub fn explicit_timeout_secs_at(path: &Path) -> Option<u64> {
    let raw = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
    value.get("timeout_secs")?.as_u64()
}

pub fn save_gate_config(cfg: &GateConfig) -> Result<()> {
    let path = gate_path()?;
    let json = serde_json::to_string_pretty(cfg)?;
    std::fs::write(path, json).context("failed to write gate.json")?;
    Ok(())
}

/// Profile used for a gate: explicit override, else verify.json, else detection.
pub fn resolve_profile(worktree: &Path, override_cmd: Option<&str>) -> VerifyProfile {
    if let Some(cmd) = override_cmd.map(str::trim).filter(|c| !c.is_empty()) {
        return VerifyProfile {
            steps: vec![VerifyStep::new(
                "gate",
                vec!["sh".into(), "-c".into(), cmd.to_string()],
            )],
        };
    }
    if let Ok(profile) = crate::agent::verify::load_profile() {
        if !profile.steps.is_empty() {
            return profile;
        }
    }
    detect_profile_in(worktree)
}

fn is_test_step(step: &StepEvidence) -> bool {
    let name = step.name.to_ascii_lowercase();
    if name.contains("test") || name == "gate" || name.contains("spec") {
        return true;
    }
    step.cmd.iter().any(|c| {
        let lc = c.to_ascii_lowercase();
        lc.contains("test")
            || lc.contains("pytest")
            || lc.contains("jest")
            || lc.contains("vitest")
            || lc.contains("mocha")
    })
}

/// Run gate steps in `cwd`. Supports SHA-256 cache, retry, and process-group deadlines.
pub fn run_gate_v2(
    profile: &VerifyProfile,
    cwd: &Path,
    head_sha: &str,
    target_head: &str,
    cache_dir: Option<&Path>,
    cfg: &GateConfig,
) -> GateVerdict {
    let start = Instant::now();

    // Invariant: empty profile NEVER vacuously passes.
    if profile.steps.is_empty() {
        return GateVerdict {
            passed: false,
            steps: vec![],
            head_sha: head_sha.to_string(),
            target_head: target_head.to_string(),
            cached: false,
            duration_ms: start.elapsed().as_millis() as u64,
            summary: "Gate unverified (V0): no verification steps configured".into(),
            level: VerificationLevel::V0Unverified,
            reason: GateReasonCode::EmptyProfile,
        };
    }

    // Cache lookup: same head+target+profile hash with prior passed marker → skip.
    if cfg.cache_enabled {
        if let Some(dir) = cache_dir {
            let key = cache_key(head_sha, target_head, profile);
            let marker = dir.join(format!("gate-{}.passed", key));
            if marker.exists() {
                let cached_level = std::fs::read_to_string(&marker)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<VerificationLevel>(raw.trim()).ok())
                    .unwrap_or(VerificationLevel::V2Tested);
                return GateVerdict {
                    passed: true,
                    steps: vec![StepEvidence {
                        name: "cache".into(),
                        cmd: vec![],
                        success: true,
                        skipped: true,
                        attempts: 0,
                        duration_ms: 0,
                        tail: vec!["cached: head unchanged".into()],
                        optional: false,
                        tool_missing: false,
                        timed_out: false,
                        zero_tests_ran: false,
                        exit_code: None,
                        output: String::new(),
                        start_error: None,
                    }],
                    head_sha: head_sha.to_string(),
                    target_head: target_head.to_string(),
                    cached: true,
                    duration_ms: start.elapsed().as_millis() as u64,
                    summary: "Gate cached (head unchanged)".into(),
                    level: cached_level,
                    reason: GateReasonCode::Cached,
                };
            }
        }
    }

    let mut steps = Vec::with_capacity(profile.steps.len());
    for step in &profile.steps {
        let evidence = run_step(step, cwd, cfg);
        steps.push(evidence);
    }

    let any_failed = steps.iter().any(|s| !s.success && !s.skipped);
    let any_timed_out = steps.iter().any(|s| s.timed_out && !s.skipped);
    let any_tool_missing = steps.iter().any(|s| s.tool_missing && !s.skipped);
    let any_executed = steps.iter().any(|s| s.success && !s.skipped);
    let any_zero_tests = steps.iter().any(|s| s.success && s.zero_tests_ran);
    let has_real_test = steps
        .iter()
        .any(|s| s.success && !s.skipped && is_test_step(s) && !s.zero_tests_ran);

    let (passed, level, reason, summary) = if any_failed {
        let reason = if any_timed_out {
            GateReasonCode::TimedOut
        } else if any_tool_missing {
            GateReasonCode::ToolMissing
        } else {
            GateReasonCode::StepFailed
        };
        let failed_names = steps
            .iter()
            .filter(|s| !s.success && !s.skipped)
            .map(|s| {
                if s.timed_out {
                    format!("{} (timed out)", s.name)
                } else if s.tool_missing {
                    format!("{} (tool missing)", s.name)
                } else {
                    s.name.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        (
            false,
            VerificationLevel::V0Unverified,
            reason,
            format!("Gate failed: {}", failed_names),
        )
    } else if !any_executed {
        let reason = if steps.iter().any(|s| s.tool_missing) {
            GateReasonCode::ToolMissing
        } else {
            GateReasonCode::EmptyProfile
        };
        (
            false,
            VerificationLevel::V0Unverified,
            reason,
            "Gate unverified (V0): all steps were skipped".into(),
        )
    } else if any_zero_tests {
        let names = steps
            .iter()
            .filter(|s| s.zero_tests_ran)
            .map(|s| s.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        (
            false,
            VerificationLevel::V1Built,
            GateReasonCode::NoTestsRan,
            format!("Gate unverified (V1): zero tests ran in {}", names),
        )
    } else if has_real_test {
        (
            true,
            VerificationLevel::V2Tested,
            GateReasonCode::Passed,
            format!("Gate passed (V2): {} step(s)", steps.len()),
        )
    } else {
        (
            true,
            VerificationLevel::V1Built,
            GateReasonCode::Passed,
            format!("Gate passed (V1 build-only): {} step(s)", steps.len()),
        )
    };

    if passed {
        if cfg.cache_enabled {
            if let Some(dir) = cache_dir {
                let _ = std::fs::create_dir_all(dir);
                let key = cache_key(head_sha, target_head, profile);
                let payload = serde_json::to_string(&level).unwrap_or_else(|_| "\"v2_tested\"".into());
                let _ = std::fs::write(dir.join(format!("gate-{}.passed", key)), payload);
            }
        }
    }

    GateVerdict {
        passed,
        steps,
        head_sha: head_sha.to_string(),
        target_head: target_head.to_string(),
        cached: false,
        duration_ms: start.elapsed().as_millis() as u64,
        summary,
        level,
        reason,
    }
}

fn cache_key(head: &str, target: &str, profile: &VerifyProfile) -> String {
    let mut hasher = Sha256::new();
    hasher.update(head.as_bytes());
    hasher.update(b"\0");
    hasher.update(target.as_bytes());
    hasher.update(b"\0");
    let profile_json = serde_json::to_string(profile).unwrap_or_default();
    hasher.update(profile_json.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

fn run_step(step: &VerifyStep, cwd: &Path, cfg: &GateConfig) -> StepEvidence {
    let max_attempts = 1 + cfg.retry_flaky;
    let mut last_tail: Vec<String> = Vec::new();
    let mut last_output = String::new();
    let mut last_code: Option<i32> = None;
    let mut last_start_error: Option<String> = None;
    let mut attempts = 0u32;
    let start = Instant::now();
    let timeout_secs = step.timeout_secs.unwrap_or(cfg.timeout_secs).max(1);
    let opts = ExecOptions::new(cwd, Duration::from_secs(timeout_secs));

    for attempt in 1..=max_attempts {
        attempts = attempt;
        let Some((cmd, args)) = step.cmd.split_first() else {
            return StepEvidence {
                name: step.name.clone(),
                cmd: step.cmd.clone(),
                success: false,
                skipped: false,
                attempts: 1,
                duration_ms: 0,
                tail: vec!["empty command".into()],
                optional: step.optional,
                tool_missing: false,
                timed_out: false,
                zero_tests_ran: false,
                exit_code: None,
                output: String::new(),
                start_error: None,
            };
        };

        let res = exec_with_deadline(cmd, args, &opts);
        match res.outcome {
            ExecOutcome::ToolMissing(msg) => {
                // Missing required tool is an immediate failure (no retries).
                // Only optional steps skip when their binary is absent.
                return StepEvidence {
                    name: step.name.clone(),
                    cmd: step.cmd.clone(),
                    success: false,
                    skipped: step.optional,
                    attempts,
                    duration_ms: start.elapsed().as_millis() as u64,
                    tail: vec![if step.optional {
                        format!("skipped (optional tool missing): {}", msg)
                    } else {
                        format!("tool missing: {}", msg)
                    }],
                    optional: step.optional,
                    tool_missing: true,
                    timed_out: false,
                    zero_tests_ran: false,
                    exit_code: None,
                    output: String::new(),
                    start_error: Some(msg),
                };
            }
            ExecOutcome::TimedOut => {
                let mut tail = res.combined_tail(29);
                tail.push(format!("timed out after {}s", timeout_secs));
                return StepEvidence {
                    name: step.name.clone(),
                    cmd: step.cmd.clone(),
                    success: false,
                    skipped: false,
                    attempts,
                    duration_ms: start.elapsed().as_millis() as u64,
                    tail,
                    optional: step.optional,
                    tool_missing: false,
                    timed_out: true,
                    zero_tests_ran: false,
                    exit_code: None,
                    output: res.combined_output(),
                    start_error: None,
                };
            }
            ExecOutcome::SpawnError(msg) => {
                last_tail = vec![format!("spawn error: {}", msg)];
                last_output = String::new();
                last_code = None;
                last_start_error = Some(msg);
            }
            ExecOutcome::Exited { success, code } => {
                last_tail = res.combined_tail(30);
                last_output = res.combined_output();
                last_code = code;
                last_start_error = None;
                if success {
                    let zero_tests_ran = detect_zero_tests_ran(&last_output);
                    return StepEvidence {
                        name: step.name.clone(),
                        cmd: step.cmd.clone(),
                        success: true,
                        skipped: false,
                        attempts,
                        duration_ms: start.elapsed().as_millis() as u64,
                        tail: last_tail,
                        optional: step.optional,
                        tool_missing: false,
                        timed_out: false,
                        zero_tests_ran,
                        exit_code: code,
                        output: last_output,
                        start_error: None,
                    };
                }
            }
        }
    }

    StepEvidence {
        name: step.name.clone(),
        cmd: step.cmd.clone(),
        success: false,
        skipped: false,
        attempts,
        duration_ms: start.elapsed().as_millis() as u64,
        tail: last_tail,
        optional: step.optional,
        tool_missing: false,
        timed_out: false,
        zero_tests_ran: false,
        exit_code: last_code,
        output: last_output,
        start_error: last_start_error,
    }
}

/// One shell command through the gate v2 step runner, for the `barkcli run`
/// gates (runner and run_cmd). Single `sh -c` step named "gate", no retry,
/// no cache, `timeout_secs` deadline. Callers keep legacy verdict semantics
/// (same exit code ⇒ same verdict) and read v2's own findings — level,
/// reason, `zero_tests_ran` — from the returned verdict as extra evidence.
pub fn run_command_gate(cmd: &str, cwd: &Path, timeout_secs: u64) -> GateVerdict {
    let profile = VerifyProfile {
        steps: vec![VerifyStep::new("gate", vec!["sh".into(), "-c".into(), cmd.to_string()])],
    };
    let cfg = GateConfig { retry_flaky: 0, cache_enabled: false, timeout_secs: timeout_secs.max(1) };
    run_gate_v2(&profile, cwd, "", "", None, &cfg)
}

/// Gate a task completion (MCP `task_complete`, server complete route): run
/// the gate in `path` (optional command override). A gate that ran and failed
/// refuses completion; a repo with no tests detected may complete but is
/// reported unverified, never "passed".
pub fn completion_gate(path: &Path, command: Option<&str>) -> Result<GateVerdict> {
    let verdict = check_worktree(path, command)?;
    if !verdict.passed && verdict.reason != GateReasonCode::EmptyProfile {
        anyhow::bail!("gate failed: {} — the task stays in progress", verdict.summary);
    }
    Ok(verdict)
}

/// Integration helper for `RunService::check`: derive head/target and run v2.
pub fn check_worktree(
    worktree: &Path,
    override_cmd: Option<&str>,
) -> Result<GateVerdict> {
    let root = crate::storage::board_dir::find_project_root()?;
    let target_head = git_out(&root, &["rev-parse", "HEAD"])?;
    let head_sha = git_out(worktree, &["rev-parse", "HEAD"])?;
    let profile = resolve_profile(worktree, override_cmd);
    let cfg = load_gate_config();
    let board_dir = crate::storage::board_dir::find_board_dir().ok();
    let cache_dir = board_dir.map(|d| d.join("gate-cache"));
    Ok(run_gate_v2(
        &profile,
        worktree,
        &head_sha,
        &target_head,
        cache_dir.as_deref(),
        &cfg,
    ))
}

use crate::util::git::git_out;

#[cfg(test)]
mod tests {
    use super::*;

    fn gate_tmp() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("bark_cmdgate_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn command_gate_records_exit_code_and_full_output() {
        let dir = gate_tmp();
        let script = "for i in $(seq 1 100); do echo line$i; done; exit 7";
        let v = run_command_gate(script, &dir, 30);
        let step = &v.steps[0];
        assert!(!v.passed);
        assert_eq!(step.exit_code, Some(7));
        assert!(step.output.contains("line1\n") && step.output.contains("line100"), "full output, not a tail");
        assert_eq!(step.start_error, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn command_gate_never_retries_or_caches() {
        let dir = gate_tmp();
        let v = run_command_gate("echo x >> runs.txt; exit 1", &dir, 30);
        assert_eq!(v.steps[0].attempts, 1);
        assert_eq!(std::fs::read_to_string(dir.join("runs.txt")).unwrap(), "x\n", "a failing gate runs once");
        assert!(!v.cached);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn command_gate_reports_zero_tests_but_keeps_exit_code_success() {
        let dir = gate_tmp();
        let v = run_command_gate("echo 'collected 0 items'", &dir, 30);
        let step = &v.steps[0];
        assert_eq!(step.exit_code, Some(0));
        assert!(step.zero_tests_ran);
        assert_eq!(v.reason, GateReasonCode::NoTestsRan);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn command_gate_timeout_and_start_error_are_flagged() {
        let dir = gate_tmp();
        let v = run_command_gate("echo started; sleep 5", &dir, 1);
        assert!(v.steps[0].timed_out);
        assert!(v.steps[0].output.contains("started"));
        let v = run_command_gate("true", std::path::Path::new("/nonexistent/bark-cwd"), 5);
        assert!(v.steps[0].start_error.is_some(), "{:?}", v.steps[0]);
        assert_eq!(v.steps[0].exit_code, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn step_evidence_output_is_never_serialized() {
        let dir = gate_tmp();
        let v = run_command_gate("echo secret-ish-output", &dir, 30);
        let json = serde_json::to_string(&v).unwrap();
        assert!(!json.contains("\"output\""), "{json}");
        assert!(json.contains("\"exit_code\":0"), "{json}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn explicit_timeout_is_read_only_when_set() {
        let dir = gate_tmp();
        let path = dir.join("gate.json");
        assert_eq!(explicit_timeout_secs_at(&path), None, "missing file");
        std::fs::write(&path, r#"{"retry_flaky":1}"#).unwrap();
        assert_eq!(explicit_timeout_secs_at(&path), None, "default is not explicit");
        std::fs::write(&path, r#"{"timeout_secs":1800}"#).unwrap();
        assert_eq!(explicit_timeout_secs_at(&path), Some(1800));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cache_key_stable() {
        let profile = VerifyProfile {
            steps: vec![VerifyStep::new("test", vec!["true".into()])],
        };
        let a = cache_key("abc", "def", &profile);
        let b = cache_key("abc", "def", &profile);
        assert_eq!(a, b);
        assert_eq!(a.len(), 64, "SHA-256 hex key expected");
        let c = cache_key("xyz", "def", &profile);
        assert_ne!(a, c);
    }

    #[test]
    fn empty_profile_gate_is_unverified() {
        let profile = VerifyProfile { steps: vec![] };
        let v = run_gate_v2(
            &profile,
            std::path::Path::new("/tmp"),
            "h",
            "t",
            None,
            &GateConfig::default(),
        );
        assert!(!v.passed, "empty profile must never vacuously pass");
        assert_eq!(v.level, VerificationLevel::V0Unverified);
        assert_eq!(v.reason, GateReasonCode::EmptyProfile);
    }

    #[test]
    fn missing_required_tool_fails_gate() {
        let profile = VerifyProfile {
            steps: vec![VerifyStep::new(
                "test",
                vec!["barkcli_nonexistent_gate_tool_999".into()],
            )],
        };
        let v = run_gate_v2(
            &profile,
            std::path::Path::new("/tmp"),
            "h",
            "t",
            None,
            &GateConfig::default(),
        );
        assert!(!v.passed);
        assert_eq!(v.level, VerificationLevel::V0Unverified);
        assert_eq!(v.reason, GateReasonCode::ToolMissing);
        assert_eq!(v.steps.len(), 1);
        assert!(v.steps[0].tool_missing);
        assert!(!v.steps[0].skipped);
        assert_eq!(v.steps[0].attempts, 1, "missing tool must not retry");
    }

    #[test]
    fn missing_optional_tool_skips_when_other_step_passes() {
        let mut opt = VerifyStep::new("lint", vec!["barkcli_nonexistent_gate_tool_999".into()]);
        opt.optional = true;
        let profile = VerifyProfile {
            steps: vec![VerifyStep::new("test", vec!["true".into()]), opt],
        };
        let v = run_gate_v2(
            &profile,
            std::path::Path::new("/tmp"),
            "h",
            "t",
            None,
            &GateConfig::default(),
        );
        assert!(v.passed);
        assert_eq!(v.level, VerificationLevel::V2Tested);
        assert!(v.steps[1].skipped);
        assert!(v.steps[1].tool_missing);
    }

    #[test]
    fn zero_tests_ran_caps_at_v1_and_does_not_pass() {
        let profile = VerifyProfile {
            steps: vec![VerifyStep::new(
                "test",
                vec!["sh".into(), "-c".into(), "echo 'running 0 tests'".into()],
            )],
        };
        let v = run_gate_v2(
            &profile,
            std::path::Path::new("/tmp"),
            "h",
            "t",
            None,
            &GateConfig::default(),
        );
        assert!(!v.passed);
        assert_eq!(v.level, VerificationLevel::V1Built);
        assert_eq!(v.reason, GateReasonCode::NoTestsRan);
        assert!(v.steps[0].zero_tests_ran);
    }

    #[cfg(unix)]
    #[test]
    fn sleeping_step_times_out_and_fails_gate() {
        let mut step = VerifyStep::new(
            "slow-test",
            vec!["sh".into(), "-c".into(), "sleep 60 & wait".into()],
        );
        step.timeout_secs = Some(1);
        let profile = VerifyProfile { steps: vec![step] };
        let cfg = GateConfig {
            retry_flaky: 1,
            cache_enabled: false,
            timeout_secs: 1,
        };
        let started = Instant::now();
        let v = run_gate_v2(
            &profile,
            std::path::Path::new("/tmp"),
            "h",
            "t",
            None,
            &cfg,
        );
        let elapsed = started.elapsed();
        assert!(!v.passed);
        assert_eq!(v.level, VerificationLevel::V0Unverified);
        assert_eq!(v.reason, GateReasonCode::TimedOut);
        assert!(v.steps[0].timed_out);
        assert_eq!(v.steps[0].attempts, 1, "timed out step must not retry");
        assert!(
            elapsed < Duration::from_secs(8),
            "gate timeout took too long: {:?}",
            elapsed
        );
    }

    #[test]
    fn gate_config_defaults() {
        let cfg = GateConfig::default();
        assert_eq!(cfg.retry_flaky, 1);
        assert!(cfg.cache_enabled);
        assert_eq!(cfg.timeout_secs, 600);
    }
}
