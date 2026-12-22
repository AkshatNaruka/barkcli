//! Trust Layer: verifiable merge receipts.
//!
//! A receipt is an immutable, local-first record of *what merged* and *what was
//! checked*. Its `content_hash` is SHA-256 over canonical JSON with the hash
//! field excluded, so editing any stored field is detectable offline.

pub mod builder;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::guard::GuardFinding;
use crate::util::redact::redact_text;

pub const RECEIPT_VERSION: u32 = 1;
/// Receipts are capped so a long-lived repo never turns listing into a crawl.
const MAX_LISTED: usize = 1_000;
const MAX_PATHS: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceLevel {
    Low,
    Medium,
    High,
}

impl ConfidenceLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AgentEvidence {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct WorkspaceEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DiffEvidence {
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
    /// Sorted, capped at 200.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Subset of `paths`.
    #[serde(default)]
    pub test_files: Vec<String>,
    /// True when a test file changed or the diff adds inline test markers
    /// (`#[test]` / `#[cfg(test)]`). Rust projects keep tests in source files.
    #[serde(default)]
    pub tests_changed: bool,
    /// Reproducible SHA-256 hex digest of the canonicalized diff/patch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_hash: Option<String>,
}

impl DiffEvidence {
    pub fn normalize(mut self) -> Self {
        self.paths.sort();
        self.paths.dedup();
        self.paths.truncate(MAX_PATHS);
        self.test_files.sort();
        self.test_files.dedup();
        self.test_files.retain(|path| self.paths.contains(path));
        self
    }

    pub fn lines(&self) -> u32 {
        self.additions.saturating_add(self.deletions)
    }

    pub fn production_changed(&self) -> bool {
        self.paths
            .iter()
            .any(|path| !self.test_files.iter().any(|test| test == path))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GateEvidence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub passed: bool,
    pub skipped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_path: Option<String>,
    /// Redacted, last 15 lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    /// Process exit code from the acceptance gate command, when recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Canonical verification gate outcome (e.g. `passed`, `failed`, `skipped`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct GuardEvidence {
    pub ran: bool,
    pub passed: bool,
    pub errors: u32,
    pub warnings: u32,
    #[serde(default)]
    pub findings: Vec<GuardFinding>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct ReviewEvidence {
    pub open_comments: u32,
    pub resolved_comments: u32,
    pub viewed_files: u32,
    pub total_files: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Confidence {
    pub level: ConfidenceLevel,
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Receipt {
    pub version: u32,
    pub id: String,
    pub card_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Reproducible SHA-256 hex digest of the packed agent context payload.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_hash: Option<String>,
    /// Content-addressed ID of the `ContextManifest` / `ContextPack` used for the run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_manifest_id: Option<String>,
    pub intent: String,
    pub agent: AgentEvidence,
    pub workspace: WorkspaceEvidence,
    pub diff: DiffEvidence,
    pub gate: GateEvidence,
    pub guard: GuardEvidence,
    pub tests_changed: bool,
    pub review: ReviewEvidence,
    pub confidence: Confidence,
    pub created_at: DateTime<Utc>,
    /// SHA-256 hex over canonical JSON excluding this field.
    pub content_hash: String,
}

impl Receipt {
    pub fn seal(&mut self) {
        self.content_hash = compute_content_hash(self);
    }

    pub fn hash_ok(&self) -> bool {
        is_valid_sha256_hex(&self.content_hash) && self.content_hash == compute_content_hash(self)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReceiptSummary {
    pub id: String,
    pub card_id: String,
    pub created_at: DateTime<Utc>,
    pub confidence: ConfidenceLevel,
    pub gate_passed: bool,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
    pub guard_errors: u32,
    pub guard_warnings: u32,
}

impl From<&Receipt> for ReceiptSummary {
    fn from(receipt: &Receipt) -> Self {
        Self {
            id: receipt.id.clone(),
            card_id: receipt.card_id.clone(),
            created_at: receipt.created_at,
            confidence: receipt.confidence.level,
            gate_passed: receipt.gate.passed && !receipt.gate.skipped,
            files: receipt.diff.files,
            additions: receipt.diff.additions,
            deletions: receipt.diff.deletions,
            guard_errors: receipt.guard.errors,
            guard_warnings: receipt.guard.warnings,
        }
    }
}

/// Input to the pure confidence function. Kept separate so every rule is
/// table-testable without constructing a whole receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfidenceInput {
    pub gate_ran: bool,
    pub gate_passed: bool,
    pub guard_ran: bool,
    pub guard_errors: u32,
    pub guard_warnings: u32,
    pub production_changed: bool,
    pub tests_changed: bool,
    pub files: u32,
    pub lines: u32,
    pub open_comments: u32,
}

impl Default for ConfidenceInput {
    fn default() -> Self {
        Self {
            gate_ran: true,
            gate_passed: true,
            guard_ran: true,
            guard_errors: 0,
            guard_warnings: 0,
            production_changed: true,
            tests_changed: true,
            files: 1,
            lines: 10,
            open_comments: 0,
        }
    }
}

pub fn assess_confidence(input: &ConfidenceInput) -> Confidence {
    let mut level = ConfidenceLevel::High;
    let mut reasons = Vec::new();

    let mut lower = |candidate: ConfidenceLevel, reason: String| {
        if candidate < level {
            level = candidate;
        }
        reasons.push(reason);
    };

    if !input.gate_ran {
        lower(ConfidenceLevel::Low, "no acceptance gate ran".into());
    } else if !input.gate_passed {
        lower(ConfidenceLevel::Low, "acceptance gate failed".into());
    }

    if !input.guard_ran {
        lower(ConfidenceLevel::Medium, "guard scan not run".into());
    }
    if input.guard_errors > 0 {
        lower(
            ConfidenceLevel::Low,
            format!("{} guard error finding(s)", input.guard_errors),
        );
    }
    if input.guard_warnings > 0 {
        lower(
            ConfidenceLevel::Medium,
            format!("{} guard warning(s)", input.guard_warnings),
        );
    }

    if input.production_changed && !input.tests_changed {
        lower(
            ConfidenceLevel::Medium,
            "production code changed without test changes".into(),
        );
    }
    if input.lines > 800 || input.files > 40 {
        lower(
            ConfidenceLevel::Medium,
            format!("large diff ({} files, {} lines)", input.files, input.lines),
        );
    }
    if input.open_comments > 0 {
        lower(
            ConfidenceLevel::Low,
            format!("{} unresolved review comment(s)", input.open_comments),
        );
    }

    if reasons.is_empty() {
        reasons.push("gate passed, guard clean, tests updated".into());
    }

    Confidence { level, reasons }
}

/// SHA-256 over canonical JSON with `content_hash` removed.
pub fn compute_content_hash(receipt: &Receipt) -> String {
    let mut value = serde_json::to_value(receipt).expect("receipt serializes");
    if let Some(object) = value.as_object_mut() {
        object.remove("content_hash");
    }
    // serde_json maps are ordered deterministically (BTreeMap), so this is a
    // stable canonical form for the same struct.
    let canonical = serde_json::to_string(&value).expect("canonical receipt serializes");
    let digest = Sha256::digest(canonical.as_bytes());
    hex(&digest)
}

/// Deterministic SHA-256 hex digest of a parsed `DiffSet`, independent of file
/// ordering or platform line endings.
pub fn compute_diff_hash(diff: &crate::guard::diff::DiffSet) -> String {
    let mut files: Vec<&crate::guard::diff::ChangedFile> = diff.files.iter().collect();
    files.sort_by(|a, b| {
        a.path
            .replace('\\', "/")
            .cmp(&b.path.replace('\\', "/"))
            .then_with(|| a.old_path.cmp(&b.old_path))
            .then_with(|| format!("{:?}", a.status).cmp(&format!("{:?}", b.status)))
    });

    let mut hasher = Sha256::new();
    hasher.update(b"bark-diff-v1\n");
    for file in files {
        let path = file.path.replace('\\', "/");
        let old_path = file
            .old_path
            .as_deref()
            .map(|p| p.replace('\\', "/"))
            .unwrap_or_default();
        hasher.update(
            format!(
                "file|{}|{}|{:?}|+{}|-{}\n",
                path, old_path, file.status, file.additions, file.deletions
            )
            .as_bytes(),
        );
        for line in &file.removed {
            let text = crate::context::normalize_line_endings(&line.text);
            hasher.update(
                format!("-|{:?}|{}\n", line.old_line, text).as_bytes(),
            );
        }
        for line in &file.added {
            let text = crate::context::normalize_line_endings(&line.text);
            hasher.update(
                format!("+|{:?}|{}\n", line.new_line, text).as_bytes(),
            );
        }
    }
    hex(&hasher.finalize())
}

/// Deterministic SHA-256 hex digest of raw unified diff/patch text with
/// normalized line endings.
pub fn compute_patch_hash(patch_text: &str) -> String {
    let normalized = crate::context::normalize_line_endings(patch_text);
    hex(&Sha256::digest(normalized.as_bytes()))
}

fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn receipts_dir(root: &Path) -> PathBuf {
    root.join(".board").join("receipts")
}

pub fn save_receipt(root: &Path, mut receipt: Receipt) -> Result<Receipt> {
    validate_id(&receipt.id)?;
    receipt.seal();

    let dir = receipts_dir(root);
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create {}", dir.display()))?;

    let json_path = dir.join(format!("{}.json", receipt.id));
    // Receipts are immutable: a second write with the same id is a no-op.
    if !json_path.exists() {
        let json = serde_json::to_string_pretty(&receipt).context("failed to serialize receipt")?;
        std::fs::write(&json_path, json)
            .with_context(|| format!("failed to write {}", json_path.display()))?;
        let md_path = dir.join(format!("{}.md", receipt.id));
        std::fs::write(&md_path, to_markdown(&receipt))
            .with_context(|| format!("failed to write {}", md_path.display()))?;
    }
    Ok(receipt)
}

pub fn load_receipt(root: &Path, id: &str) -> Result<Receipt> {
    validate_id(id)?;
    let path = receipts_dir(root).join(format!("{id}.json"));
    let content =
        std::fs::read_to_string(&path).with_context(|| format!("receipt `{id}` not found"))?;
    let receipt: Receipt = serde_json::from_str(&content)
        .with_context(|| format!("failed to parse {}", path.display()))?;
    Ok(receipt)
}

pub fn read_markdown(root: &Path, id: &str) -> Result<String> {
    validate_id(id)?;
    let path = receipts_dir(root).join(format!("{id}.md"));
    std::fs::read_to_string(&path).with_context(|| format!("receipt `{id}` not found"))
}

#[cfg(test)]
thread_local! {
    static RECEIPT_PARSE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub fn reset_receipt_parse_count() {
    RECEIPT_PARSE_COUNT.with(|c| c.set(0));
}

#[cfg(test)]
pub fn receipt_parse_count() -> usize {
    RECEIPT_PARSE_COUNT.with(|c| c.get())
}

fn read_receipt_entry(path: &Path) -> Option<Receipt> {
    if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
        return None;
    }
    let id = path.file_stem().and_then(|stem| stem.to_str())?;
    if !id.starts_with("rcpt_") {
        return None;
    }
    let content = std::fs::read_to_string(path).ok()?;
    #[cfg(test)]
    RECEIPT_PARSE_COUNT.with(|c| c.set(c.get() + 1));
    serde_json::from_str::<Receipt>(&content).ok()
}

fn is_newer_receipt(candidate: &Receipt, current: &Receipt) -> bool {
    candidate
        .created_at
        .cmp(&current.created_at)
        .then_with(|| candidate.id.cmp(&current.id))
        .is_gt()
}

/// Scan `.board/receipts` once and return the newest receipt per `card_id`.
/// Uses the same `(created_at, id)` ordering as [`list_receipts`].
pub fn latest_receipts_by_card(root: &Path) -> Result<HashMap<String, Receipt>> {
    let dir = receipts_dir(root);
    if !dir.is_dir() {
        return Ok(HashMap::new());
    }
    let mut latest: HashMap<String, Receipt> = HashMap::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let Some(receipt) = read_receipt_entry(&entry.path()) else {
            continue;
        };
        match latest.get_mut(&receipt.card_id) {
            Some(existing) => {
                if is_newer_receipt(&receipt, existing) {
                    *existing = receipt;
                }
            }
            None => {
                latest.insert(receipt.card_id.clone(), receipt);
            }
        }
    }
    Ok(latest)
}

/// All receipts, newest first, optionally filtered by card.
pub fn list_receipts(root: &Path, card_id: Option<&str>) -> Result<Vec<Receipt>> {
    let dir = receipts_dir(root);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut receipts = Vec::new();
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        let Some(receipt) = read_receipt_entry(&entry.path()) else {
            continue;
        };
        if let Some(card) = card_id {
            if receipt.card_id != card {
                continue;
            }
        }
        receipts.push(receipt);
    }
    receipts.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    receipts.truncate(MAX_LISTED);
    Ok(receipts)
}

/// Accept either an exact `rcpt_…` id or a card id; card ids resolve to the
/// newest receipt for that card.
pub fn find_receipt(root: &Path, selector: &str) -> Result<Receipt> {
    if selector.starts_with("rcpt_") {
        return load_receipt(root, selector);
    }
    list_receipts(root, Some(selector))?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow::anyhow!("no receipt found for card `{selector}`"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Verification {
    pub receipt_id: String,
    pub valid: bool,
    pub hash_ok: bool,
    pub branch_moved: Option<bool>,
    pub gate: Option<GateEvidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_hash_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_hash_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_consistent: Option<bool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

/// Recompute the receipt hash and validate all bound fields (context hash,
/// diff hash, gate consistency, and optionally branch head and gate rerun).
/// Fails closed on any tampering or inconsistency.
/// Shared by the CLI and MCP so both report the same verdict.
pub fn verify_receipt(root: &Path, selector: &str, rerun_gate: bool) -> Result<Verification> {
    let receipt = find_receipt(root, selector)?;
    let mut errors = Vec::new();

    let hash_ok = receipt.hash_ok();
    if !hash_ok {
        errors.push("content_hash mismatch or invalid".into());
    }

    let context_hash_ok = verify_context_binding(root, &receipt, &mut errors);
    let diff_hash_ok = verify_diff_binding(root, &receipt, &mut errors);
    let gate_consistent = Some(verify_gate_consistency(&receipt.gate, &mut errors));

    let branch_moved = branch_moved(root, &receipt);
    if branch_moved == Some(true) {
        errors.push("branch head moved since receipt was recorded".into());
    }

    let gate = if rerun_gate {
        Some(rerun_gate_command(root, &receipt.gate)?)
    } else {
        None
    };
    let gate_ok = gate
        .as_ref()
        .map(|gate| gate.passed || gate.skipped)
        .unwrap_or(true);
    if !gate_ok {
        errors.push("rerun gate failed".into());
    }

    let valid = hash_ok
        && branch_moved != Some(true)
        && gate_ok
        && context_hash_ok != Some(false)
        && diff_hash_ok != Some(false)
        && gate_consistent != Some(false);
    Ok(Verification {
        receipt_id: receipt.id,
        valid,
        hash_ok,
        branch_moved,
        gate,
        context_hash_ok,
        diff_hash_ok,
        gate_consistent,
        errors,
    })
}

fn verify_context_binding(root: &Path, receipt: &Receipt, errors: &mut Vec<String>) -> Option<bool> {
    let recorded = receipt.context_hash.as_deref()?;
    if !is_valid_sha256_hex(recorded) {
        errors.push("context_hash is not a valid SHA-256 hex digest".into());
        return Some(false);
    }

    if let Some(manifest_id) = receipt.context_manifest_id.as_deref() {
        let board_dir = root.join(".board");
        if board_dir.is_dir() {
            let store = crate::context::ContextStore::new(board_dir);
            if let Ok(pack) = store.load_pack(manifest_id) {
                let recomputed = crate::context::compute_context_hash(&pack.prompt);
                if recomputed != recorded
                    || (!pack.context_hash.is_empty() && pack.context_hash != recorded)
                {
                    errors.push(format!(
                        "context_hash does not match stored context pack `{manifest_id}`"
                    ));
                    return Some(false);
                }
            } else if let Ok(manifest) = store.load_manifest(manifest_id) {
                if !manifest.context_hash.is_empty() && manifest.context_hash != recorded {
                    errors.push(format!(
                        "context_hash does not match stored context manifest `{manifest_id}`"
                    ));
                    return Some(false);
                }
            }
        }
    }

    Some(true)
}

fn verify_diff_binding(root: &Path, receipt: &Receipt, errors: &mut Vec<String>) -> Option<bool> {
    let recorded = receipt.diff.diff_hash.as_deref()?;
    if !is_valid_sha256_hex(recorded) {
        errors.push("diff_hash is not a valid SHA-256 hex digest".into());
        return Some(false);
    }

    if let (Some(base), Some(head)) = (
        receipt.workspace.base_sha.as_deref(),
        receipt.workspace.head_sha.as_deref(),
    ) {
        if git_commit_exists(root, base) && git_commit_exists(root, head) {
            let two_dot = crate::guard::diff::diff_for_scope(
                root,
                &crate::guard::diff::DiffScope::Range(format!("{base}..{head}")),
            )
            .ok()
            .map(|d| compute_diff_hash(&d));
            let matches_two_dot = two_dot.as_deref() == Some(recorded);
            if !matches_two_dot {
                let three_dot = crate::guard::diff::diff_for_scope(
                    root,
                    &crate::guard::diff::DiffScope::Range(format!("{base}...{head}")),
                )
                .ok()
                .map(|d| compute_diff_hash(&d));
                if three_dot.as_deref() != Some(recorded) {
                    errors.push("diff_hash does not match git diff for recorded base..head".into());
                    return Some(false);
                }
            }
        }
    }

    Some(true)
}

fn git_commit_exists(root: &Path, sha: &str) -> bool {
    if sha.trim().is_empty() {
        return false;
    }
    crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn verify_gate_consistency(gate: &GateEvidence, errors: &mut Vec<String>) -> bool {
    let mut ok = true;
    if gate.skipped && gate.passed {
        errors.push("gate cannot be both skipped and passed".into());
        ok = false;
    }
    if !gate.skipped {
        if let Some(code) = gate.exit_code {
            if (code == 0) != gate.passed {
                errors.push(format!(
                    "gate exit_code ({code}) contradicts passed={}",
                    gate.passed
                ));
                ok = false;
            }
        }
    }
    if let Some(outcome) = gate.outcome.as_deref() {
        let valid_outcome = match outcome {
            "passed" => gate.passed && !gate.skipped,
            "skipped" => gate.skipped && !gate.passed,
            "failed" | "error" | "stale" => !gate.passed && !gate.skipped,
            "not_run" => !gate.passed,
            _ => false,
        };
        if !valid_outcome {
            errors.push(format!(
                "gate outcome `{outcome}` contradicts passed={} skipped={}",
                gate.passed, gate.skipped
            ));
            ok = false;
        }
    }
    ok
}

fn branch_moved(root: &Path, receipt: &Receipt) -> Option<bool> {
    let branch = receipt.workspace.branch.as_deref()?;
    let recorded = receipt.workspace.head_sha.as_deref()?;
    let output = crate::util::git::git_command()
        .arg("-C")
        .arg(root)
        .args(["rev-parse", branch])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let current = String::from_utf8_lossy(&output.stdout).trim().to_string();
    Some(current != recorded)
}

fn rerun_gate_command(root: &Path, gate: &GateEvidence) -> Result<GateEvidence> {
    let Some(command) = &gate.command else {
        return Ok(GateEvidence {
            skipped: true,
            ..gate.clone()
        });
    };

    let started = Instant::now();
    let output = Command::new("sh")
        .arg("-c")
        .arg(command)
        .current_dir(root)
        .output()
        .with_context(|| format!("failed to run `{command}`"))?;
    let duration_ms = started.elapsed().as_millis() as u64;

    let exit_code = output.status.code();
    let passed = output.status.success();
    Ok(GateEvidence {
        command: Some(command.clone()),
        passed,
        skipped: false,
        duration_ms: Some(duration_ms),
        log_path: gate.log_path.clone(),
        tail: Some(tail_of(&output.stdout, &output.stderr)),
        finished_at: Some(Utc::now()),
        exit_code,
        outcome: Some(if passed { "passed" } else { "failed" }.to_string()),
    })
}

fn tail_of(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::from_utf8_lossy(stdout).to_string();
    let stderr = String::from_utf8_lossy(stderr);
    if !text.is_empty() && !stderr.is_empty() {
        text.push('\n');
    }
    text.push_str(&stderr);
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(15);
    redact_text(&lines[start..].join("\n"))
}

pub fn to_markdown(receipt: &Receipt) -> String {
    let mut out = String::new();
    out.push_str(&format!("# Merge receipt `{}`\n\n", receipt.id));
    out.push_str(&format!(
        "- **Card:** {} — {}\n",
        receipt.card_id, receipt.intent
    ));
    out.push_str(&format!(
        "- **Created:** {}\n",
        receipt.created_at.to_rfc3339()
    ));
    out.push_str(&format!(
        "- **Confidence:** {}\n",
        receipt.confidence.level.as_str().to_uppercase()
    ));
    if let Some(run_id) = &receipt.run_id {
        out.push_str(&format!("- **Run:** {run_id}\n"));
    }
    out.push('\n');

    out.push_str("## What merged\n\n");
    if let Some(branch) = &receipt.workspace.branch {
        out.push_str(&format!("- Branch: `{branch}`\n"));
    }
    out.push_str(&format!(
        "- Base → head: `{}` → `{}`\n",
        short(&receipt.workspace.base_sha),
        short(&receipt.workspace.head_sha)
    ));
    out.push_str(&format!(
        "- Diff: {} files, +{} −{}\n",
        receipt.diff.files, receipt.diff.additions, receipt.diff.deletions
    ));
    out.push_str(&format!(
        "- Tests changed: {}\n",
        if receipt.tests_changed { "yes" } else { "no" }
    ));
    if !receipt.diff.paths.is_empty() {
        out.push_str("\n<details><summary>Changed files</summary>\n\n");
        for path in &receipt.diff.paths {
            out.push_str(&format!("- `{path}`\n"));
        }
        out.push_str("\n</details>\n");
    }
    out.push('\n');

    out.push_str("## Gate\n\n");
    if receipt.gate.skipped {
        out.push_str("- **Skipped** (no acceptance gate ran)\n");
    } else {
        out.push_str(&format!(
            "- **{}**{}\n",
            if receipt.gate.passed {
                "Passed"
            } else {
                "Failed"
            },
            receipt
                .gate
                .duration_ms
                .map(|ms| format!(" in {:.1}s", ms as f64 / 1000.0))
                .unwrap_or_default()
        ));
        if let Some(command) = &receipt.gate.command {
            out.push_str(&format!("- Command: `{}`\n", command.replace('`', "'")));
        }
        if let Some(log_path) = &receipt.gate.log_path {
            out.push_str(&format!("- Log: `{log_path}`\n"));
        }
        if let Some(tail) = &receipt.gate.tail {
            out.push_str("\n```text\n");
            out.push_str(tail.trim_end());
            out.push_str("\n```\n");
        }
    }
    out.push('\n');

    out.push_str("## Guard\n\n");
    if !receipt.guard.ran {
        out.push_str("- Guard did not run\n");
    } else {
        out.push_str(&format!(
            "- {} error(s), {} warning(s) — {}\n",
            receipt.guard.errors,
            receipt.guard.warnings,
            if receipt.guard.passed {
                "passed"
            } else {
                "failed"
            }
        ));
        if !receipt.guard.findings.is_empty() {
            out.push_str("\n| Severity | Check | Location | Message |\n");
            out.push_str("|---|---|---|---|\n");
            for finding in &receipt.guard.findings {
                let location = match finding.line {
                    Some(line) => format!("{}:{}", finding.path, line),
                    None => finding.path.clone(),
                };
                out.push_str(&format!(
                    "| {} | {} | `{}` | {} |\n",
                    finding.severity.as_str().to_uppercase(),
                    finding.check.as_str(),
                    escape_cell(&location),
                    escape_cell(&finding.message)
                ));
            }
        }
    }
    out.push('\n');

    out.push_str("## Review\n\n");
    out.push_str(&format!(
        "- {} open comment(s), {} resolved\n",
        receipt.review.open_comments, receipt.review.resolved_comments
    ));
    out.push_str(&format!(
        "- {}/{} file(s) viewed\n",
        receipt.review.viewed_files, receipt.review.total_files
    ));
    out.push('\n');

    out.push_str("## Why this confidence\n\n");
    for reason in &receipt.confidence.reasons {
        out.push_str(&format!("- {reason}\n"));
    }
    out.push('\n');

    out.push_str("## Integrity\n\n");
    out.push_str(&format!("- SHA-256: `{}`\n", receipt.content_hash));
    if let Some(context_hash) = &receipt.context_hash {
        out.push_str(&format!("- Context SHA-256: `{context_hash}`\n"));
    }
    if let Some(diff_hash) = &receipt.diff.diff_hash {
        out.push_str(&format!("- Diff SHA-256: `{diff_hash}`\n"));
    }
    out.push_str(&format!(
        "- Verify: `barkcli receipt verify {}`\n",
        receipt.id
    ));
    out.push_str("\n_This receipt proves process, not correctness._\n");
    out
}

fn short(sha: &Option<String>) -> &str {
    sha.as_deref()
        .map(|value| {
            if value.len() > 12 {
                &value[..12]
            } else {
                value
            }
        })
        .unwrap_or("unknown")
}

fn escape_cell(value: &str) -> String {
    value.replace('|', "\\|").replace('\n', " ")
}

fn validate_id(id: &str) -> Result<()> {
    if !id.starts_with("rcpt_")
        || id.len() > 80
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
    {
        bail!("invalid receipt id `{id}`");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{CheckId, Severity};

    fn sample_receipt() -> Receipt {
        let mut receipt = Receipt {
            version: RECEIPT_VERSION,
            id: "rcpt_abc123def456".into(),
            card_id: "c-1".into(),
            task_id: None,
            run_id: Some("run-1".into()),
            thread_id: None,
            context_hash: None,
            context_manifest_id: None,
            intent: "Fix login".into(),
            agent: AgentEvidence {
                provider: "opencode".into(),
                model: Some("m".into()),
                role: Some("coder".into()),
                agent_id: None,
            },
            workspace: WorkspaceEvidence {
                branch: Some("feat/login".into()),
                base_sha: Some("aaaaaaaaaaaaaaaa".into()),
                head_sha: Some("bbbbbbbbbbbbbbbb".into()),
                worktree: None,
            },
            diff: DiffEvidence {
                files: 2,
                additions: 10,
                deletions: 2,
                paths: vec!["src/a.rs".into(), "src/a_test.rs".into()],
                test_files: vec!["src/a_test.rs".into()],
                tests_changed: true,
                diff_hash: None,
            }
            .normalize(),
            gate: GateEvidence {
                command: Some("cargo test".into()),
                passed: true,
                skipped: false,
                duration_ms: Some(1200),
                log_path: None,
                tail: Some("ok".into()),
                finished_at: None,
                exit_code: Some(0),
                outcome: Some("passed".into()),
            },
            guard: GuardEvidence {
                ran: true,
                passed: false,
                errors: 0,
                warnings: 1,
                findings: vec![GuardFinding::new(
                    CheckId::MissingTests,
                    Severity::Warn,
                    "src/a.rs",
                    None,
                    "no tests",
                )],
            },
            tests_changed: true,
            review: ReviewEvidence {
                open_comments: 0,
                resolved_comments: 1,
                viewed_files: 2,
                total_files: 2,
            },
            confidence: Confidence {
                level: ConfidenceLevel::Medium,
                reasons: vec!["1 guard warning(s)".into()],
            },
            created_at: Utc::now(),
            content_hash: String::new(),
        };
        receipt.seal();
        receipt
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bark_receipt_{}_{}",
            name,
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clean_input_is_high_confidence() {
        let confidence = assess_confidence(&ConfidenceInput::default());
        assert_eq!(confidence.level, ConfidenceLevel::High);
        assert_eq!(
            confidence.reasons,
            vec!["gate passed, guard clean, tests updated"]
        );
    }

    #[test]
    fn confidence_rules_lower_the_minimum() {
        let cases = [
            (
                ConfidenceInput {
                    gate_ran: false,
                    ..Default::default()
                },
                ConfidenceLevel::Low,
                "no acceptance gate",
            ),
            (
                ConfidenceInput {
                    gate_passed: false,
                    ..Default::default()
                },
                ConfidenceLevel::Low,
                "gate failed",
            ),
            (
                ConfidenceInput {
                    guard_ran: false,
                    ..Default::default()
                },
                ConfidenceLevel::Medium,
                "guard scan not run",
            ),
            (
                ConfidenceInput {
                    guard_errors: 2,
                    ..Default::default()
                },
                ConfidenceLevel::Low,
                "guard error",
            ),
            (
                ConfidenceInput {
                    guard_warnings: 3,
                    ..Default::default()
                },
                ConfidenceLevel::Medium,
                "guard warning",
            ),
            (
                ConfidenceInput {
                    tests_changed: false,
                    ..Default::default()
                },
                ConfidenceLevel::Medium,
                "without test changes",
            ),
            (
                ConfidenceInput {
                    files: 41,
                    ..Default::default()
                },
                ConfidenceLevel::Medium,
                "large diff",
            ),
            (
                ConfidenceInput {
                    open_comments: 1,
                    ..Default::default()
                },
                ConfidenceLevel::Low,
                "unresolved review comment",
            ),
        ];
        for (input, expected, needle) in cases {
            let confidence = assess_confidence(&input);
            assert_eq!(confidence.level, expected, "{needle}");
            assert!(
                confidence
                    .reasons
                    .iter()
                    .any(|reason| reason.contains(needle)),
                "missing reason `{needle}` in {:?}",
                confidence.reasons
            );
        }
    }

    #[test]
    fn gate_failure_wins_over_guard_warning() {
        let confidence = assess_confidence(&ConfidenceInput {
            gate_passed: false,
            guard_warnings: 1,
            ..Default::default()
        });
        assert_eq!(confidence.level, ConfidenceLevel::Low);
        assert!(confidence.reasons.iter().any(|r| r.contains("gate failed")));
        assert!(confidence
            .reasons
            .iter()
            .any(|r| r.contains("guard warning")));
    }

    #[test]
    fn hash_is_stable_and_detects_tampering() {
        let receipt = sample_receipt();
        assert!(receipt.hash_ok());
        assert_eq!(
            compute_content_hash(&receipt),
            compute_content_hash(&receipt)
        );

        let mut tampered = receipt.clone();
        tampered.diff.additions += 1;
        assert!(!tampered.hash_ok());

        let mut relabelled = receipt;
        relabelled.card_id = "c-2".into();
        assert!(!relabelled.hash_ok());
    }

    #[test]
    fn hash_does_not_include_itself() {
        let mut receipt = sample_receipt();
        let original = receipt.content_hash.clone();
        receipt.content_hash = "deadbeef".into();
        assert_eq!(compute_content_hash(&receipt), original);
    }

    #[test]
    fn saves_loads_and_reads_markdown() {
        let dir = temp_dir("save");
        let receipt = sample_receipt();
        let id = receipt.id.clone();
        let saved = save_receipt(&dir, receipt).unwrap();
        assert!(saved.hash_ok());
        assert!(receipts_dir(&dir).join(format!("{id}.json")).is_file());
        assert!(receipts_dir(&dir).join(format!("{id}.md")).is_file());

        let loaded = load_receipt(&dir, &id).unwrap();
        assert_eq!(loaded.id, id);
        assert!(loaded.content_hash == saved.content_hash);

        let markdown = read_markdown(&dir, &id).unwrap();
        assert!(markdown.contains("Merge receipt"));
        assert!(markdown.contains("cargo test"));
        assert!(markdown.contains("proves process, not correctness"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn lists_newest_first_and_filters_by_card() {
        let dir = temp_dir("list");
        let mut first = sample_receipt();
        first.id = "rcpt_first000001".into();
        first.card_id = "c-1".into();
        first.created_at = Utc::now() - chrono::Duration::seconds(10);
        first.seal();
        let mut second = sample_receipt();
        second.id = "rcpt_second00002".into();
        second.card_id = "c-2".into();
        second.seal();

        save_receipt(&dir, first).unwrap();
        save_receipt(&dir, second).unwrap();

        let all = list_receipts(&dir, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].card_id, "c-2");

        let filtered = list_receipts(&dir, Some("c-1")).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(find_receipt(&dir, "c-1").unwrap().card_id, "c-1");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn latest_receipts_by_card_scans_once_and_matches_list_receipts() {
        let dir = temp_dir("latest_by_card");
        let base_time = Utc::now();

        let mut c1_old = sample_receipt();
        c1_old.id = "rcpt_c1_old0001".into();
        c1_old.card_id = "c-1".into();
        c1_old.created_at = base_time - chrono::Duration::seconds(30);
        c1_old.seal();

        let mut c1_new = sample_receipt();
        c1_new.id = "rcpt_c1_new0002".into();
        c1_new.card_id = "c-1".into();
        c1_new.created_at = base_time - chrono::Duration::seconds(5);
        c1_new.seal();

        // Same timestamp tie-break should pick lexicographically larger id.
        let mut c2_a = sample_receipt();
        c2_a.id = "rcpt_c2_a000001".into();
        c2_a.card_id = "c-2".into();
        c2_a.created_at = base_time;
        c2_a.seal();

        let mut c2_b = sample_receipt();
        c2_b.id = "rcpt_c2_b000002".into();
        c2_b.card_id = "c-2".into();
        c2_b.created_at = base_time;
        c2_b.seal();

        save_receipt(&dir, c1_old).unwrap();
        save_receipt(&dir, c1_new).unwrap();
        save_receipt(&dir, c2_a).unwrap();
        save_receipt(&dir, c2_b).unwrap();

        reset_receipt_parse_count();
        let latest = latest_receipts_by_card(&dir).unwrap();
        assert_eq!(receipt_parse_count(), 4);
        assert_eq!(latest.len(), 2);
        assert_eq!(latest["c-1"].id, "rcpt_c1_new0002");
        assert_eq!(latest["c-2"].id, "rcpt_c2_b000002");

        // Must match `list_receipts` first element for each card.
        assert_eq!(
            latest["c-1"].id,
            list_receipts(&dir, Some("c-1")).unwrap()[0].id
        );
        assert_eq!(
            latest["c-2"].id,
            list_receipts(&dir, Some("c-2")).unwrap()[0].id
        );

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn immutable_second_write_keeps_original() {
        let dir = temp_dir("immutable");
        let receipt = sample_receipt();
        let id = receipt.id.clone();
        save_receipt(&dir, receipt.clone()).unwrap();

        let mut changed = receipt;
        changed.intent = "different".into();
        save_receipt(&dir, changed).unwrap();

        assert_eq!(load_receipt(&dir, &id).unwrap().intent, "Fix login");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_path_like_ids() {
        assert!(validate_id("rcpt_../escape").is_err());
        assert!(validate_id("../../etc/passwd").is_err());
        assert!(validate_id("rcpt_ok").is_ok());
    }

    #[test]
    fn diff_evidence_normalizes_and_caps() {
        let mut paths: Vec<String> = (0..250).map(|i| format!("src/{i}.rs")).collect();
        paths.push("src/0.rs".into());
        let evidence = DiffEvidence {
            files: 251,
            additions: 1,
            deletions: 1,
            paths,
            test_files: vec!["src/missing_test.rs".into(), "src/1.rs".into()],
            tests_changed: false,
            diff_hash: None,
        }
        .normalize();
        assert_eq!(evidence.paths.len(), 200);
        assert_eq!(evidence.paths[0], "src/0.rs");
        assert_eq!(evidence.test_files, vec!["src/1.rs"]);
    }

    #[test]
    fn markdown_escapes_table_cells() {
        let mut receipt = sample_receipt();
        receipt.guard.findings[0].message = "a | b".into();
        let markdown = to_markdown(&receipt);
        assert!(markdown.contains("a \\| b"));
    }

    #[test]
    fn tail_keeps_last_15_lines_and_redacts() {
        let mut stdout = String::new();
        for index in 0..20 {
            stdout.push_str(&format!("line {index}\n"));
        }
        stdout.push_str(&format!("token sk-{}\n", "a".repeat(30)));
        let tail = tail_of(stdout.as_bytes(), b"");
        assert!(!tail.contains("line 4"));
        assert!(tail.contains("line 19"));
        assert!(!tail.contains("sk-aaaa"));
        assert!(tail.contains("[REDACTED]"));
    }

    #[test]
    fn compute_diff_hash_is_order_and_line_ending_independent() {
        let diff_a = crate::guard::diff::parse_unified_diff(
            "diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-old\r\n+new\r\n\
             diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\r\n+y\r\n",
        );
        let diff_b = crate::guard::diff::parse_unified_diff(
            "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1 +1 @@\n-x\n+y\n\
             diff --git a/src/b.rs b/src/b.rs\n--- a/src/b.rs\n+++ b/src/b.rs\n@@ -1 +1 @@\n-old\n+new\n",
        );
        let ds_a = crate::guard::diff::DiffSet {
            files: diff_a,
            ..Default::default()
        };
        let ds_b = crate::guard::diff::DiffSet {
            files: diff_b,
            ..Default::default()
        };
        assert_eq!(compute_diff_hash(&ds_a), compute_diff_hash(&ds_b));

        let mut ds_c = ds_b;
        ds_c.files[0].added[0].text.push('!');
        assert_ne!(compute_diff_hash(&ds_a), compute_diff_hash(&ds_c));
    }

    #[test]
    fn verify_receipt_detects_tampering_on_every_bound_field() {
        let dir = temp_dir("tamper_fields");
        let mut receipt = sample_receipt();
        receipt.context_hash = Some(crate::context::compute_context_hash("packed context v1"));
        receipt.context_manifest_id = Some("manifest-123".into());
        receipt.diff.diff_hash = Some(compute_patch_hash("diff --git a/a.rs b/a.rs\n+ok\n"));
        receipt.seal();
        let saved = save_receipt(&dir, receipt).unwrap();

        let ok = verify_receipt(&dir, &saved.id, false).unwrap();
        assert!(ok.valid, "untampered receipt must verify: {:?}", ok.errors);
        assert!(ok.hash_ok);
        assert_eq!(ok.context_hash_ok, Some(true));
        assert_eq!(ok.diff_hash_ok, Some(true));
        assert_eq!(ok.gate_consistent, Some(true));

        let json_path = receipts_dir(&dir).join(format!("{}.json", saved.id));
        let original_json = std::fs::read_to_string(&json_path).unwrap();

        type ReceiptMutation = (&'static str, Box<dyn Fn(&mut Receipt)>);
        let mutations: Vec<ReceiptMutation> = vec![
            (
                "context_hash",
                Box::new(|r| {
                    r.context_hash = Some(crate::context::compute_context_hash("tampered"));
                }),
            ),
            (
                "context_manifest_id",
                Box::new(|r| r.context_manifest_id = Some("manifest-evil".into())),
            ),
            ("run_id", Box::new(|r| r.run_id = Some("run-evil".into()))),
            (
                "base_sha",
                Box::new(|r| r.workspace.base_sha = Some("1111111111111111".into())),
            ),
            (
                "head_sha",
                Box::new(|r| r.workspace.head_sha = Some("2222222222222222".into())),
            ),
            (
                "diff_hash",
                Box::new(|r| r.diff.diff_hash = Some(compute_patch_hash("tampered diff"))),
            ),
            ("gate.passed", Box::new(|r| r.gate.passed = false)),
            ("gate.skipped", Box::new(|r| r.gate.skipped = true)),
            ("gate.exit_code", Box::new(|r| r.gate.exit_code = Some(1))),
            (
                "gate.outcome",
                Box::new(|r| r.gate.outcome = Some("failed".into())),
            ),
            ("guard.passed", Box::new(|r| r.guard.passed = true)),
            ("intent", Box::new(|r| r.intent = "tampered intent".into())),
        ];

        for (label, mutate) in mutations {
            let mut tampered: Receipt = serde_json::from_str(&original_json).unwrap();
            mutate(&mut tampered);
            std::fs::write(&json_path, serde_json::to_string_pretty(&tampered).unwrap()).unwrap();
            let v = verify_receipt(&dir, &saved.id, false).unwrap();
            assert!(!v.valid, "tampering `{label}` must fail verification");
            assert!(!v.hash_ok, "tampering `{label}` must invalidate content_hash");
        }

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn verify_receipt_fails_closed_on_mismatched_context_diff_and_gate_even_if_resealed() {
        let dir = temp_dir("fail_closed");
        // Initialize a real git repo with two commits so verify_receipt validates diff_hash against git.
        let run_git = |args: &[&str]| {
            let status = crate::util::git::git_command()
                .arg("-C")
                .arg(&dir)
                .args(args)
                .status()
                .unwrap();
            assert!(status.success(), "git {args:?} failed");
        };
        run_git(&["init", "-q"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        std::fs::write(dir.join("hello.txt"), "v1\n").unwrap();
        run_git(&["add", "hello.txt"]);
        run_git(&["commit", "-q", "-m", "base"]);
        let base_sha = String::from_utf8(
            crate::util::git::git_command()
                .arg("-C")
                .arg(&dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();

        std::fs::write(dir.join("hello.txt"), "v2\n").unwrap();
        run_git(&["add", "hello.txt"]);
        run_git(&["commit", "-q", "-m", "head"]);
        let head_sha = String::from_utf8(
            crate::util::git::git_command()
                .arg("-C")
                .arg(&dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap()
        .trim()
        .to_string();

        let real_diff = crate::guard::diff::diff_for_scope(
            &dir,
            &crate::guard::diff::DiffScope::Range(format!("{base_sha}..{head_sha}")),
        )
        .unwrap();
        let real_diff_hash = compute_diff_hash(&real_diff);

        // Compile and persist a real context pack in `.board/context/`.
        std::fs::create_dir_all(dir.join(".board")).unwrap();
        let engine = crate::context::ContextEngine::new(
            &dir,
            "dev",
            crate::context::ContextStore::new(dir.join(".board")),
            crate::skills::SkillRegistry { skills: Vec::new() },
            crate::context::ContextSettings::default(),
        );
        let card = crate::models::card::Card::new("c-1", "Update hello", "todo");
        let pack = engine
            .compile_and_store(&crate::context::CompileRequest {
                thread_id: "c-1".into(),
                card_id: "c-1".into(),
                card,
                run_id: Some("run-1".into()),
                role: Some("builder".into()),
                provider: "fake".into(),
                permission_mode: "auto".into(),
                extra_prompt: None,
                explicit_skills: vec![],
                budget_tokens: None,
            })
            .unwrap();

        let mut base_rcpt = sample_receipt();
        base_rcpt.workspace.branch = None;
        base_rcpt.workspace.base_sha = Some(base_sha);
        base_rcpt.workspace.head_sha = Some(head_sha);
        base_rcpt.diff.diff_hash = Some(real_diff_hash);
        base_rcpt.context_hash = Some(pack.context_hash.clone());
        base_rcpt.context_manifest_id = Some(pack.id.clone());
        base_rcpt.seal();
        save_receipt(&dir, base_rcpt.clone()).unwrap();

        // Valid baseline passes all checks.
        let v_ok = verify_receipt(&dir, &base_rcpt.id, false).unwrap();
        assert!(v_ok.valid, "{:?}", v_ok.errors);
        assert_eq!(v_ok.context_hash_ok, Some(true));
        assert_eq!(v_ok.diff_hash_ok, Some(true));
        assert_eq!(v_ok.gate_consistent, Some(true));

        let json_path = receipts_dir(&dir).join(format!("{}.json", base_rcpt.id));

        // 1. Re-sealed receipt with wrong diff_hash fails closed against git base..head.
        let mut bad_diff = base_rcpt.clone();
        bad_diff.diff.diff_hash = Some(compute_patch_hash("forged patch"));
        bad_diff.seal();
        std::fs::write(&json_path, serde_json::to_string_pretty(&bad_diff).unwrap()).unwrap();
        let v_diff = verify_receipt(&dir, &base_rcpt.id, false).unwrap();
        assert!(!v_diff.valid);
        assert_eq!(v_diff.diff_hash_ok, Some(false));

        // 2. Re-sealed receipt with wrong context_hash fails closed against stored context pack.
        let mut bad_ctx = base_rcpt.clone();
        bad_ctx.context_hash = Some(crate::context::compute_context_hash("forged context"));
        bad_ctx.seal();
        std::fs::write(&json_path, serde_json::to_string_pretty(&bad_ctx).unwrap()).unwrap();
        let v_ctx = verify_receipt(&dir, &base_rcpt.id, false).unwrap();
        assert!(!v_ctx.valid);
        assert_eq!(v_ctx.context_hash_ok, Some(false));

        // 3. Re-sealed receipt with contradictory gate exit_code fails closed.
        let mut bad_gate = base_rcpt.clone();
        bad_gate.gate.passed = true;
        bad_gate.gate.exit_code = Some(2);
        bad_gate.seal();
        std::fs::write(&json_path, serde_json::to_string_pretty(&bad_gate).unwrap()).unwrap();
        let v_gate = verify_receipt(&dir, &base_rcpt.id, false).unwrap();
        assert!(!v_gate.valid);
        assert_eq!(v_gate.gate_consistent, Some(false));

        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn legacy_receipt_json_without_new_fields_remains_valid() {
        let dir = temp_dir("legacy");
        // Simulate a legacy v1 receipt JSON saved before context_hash / diff_hash / gate.outcome existed.
        let legacy_value = serde_json::json!({
            "version": 1,
            "id": "rcpt_legacy000001",
            "card_id": "c-legacy",
            "run_id": "run-legacy",
            "intent": "Legacy merge",
            "agent": { "provider": "opencode" },
            "workspace": { "base_sha": "aaaa", "head_sha": "bbbb" },
            "diff": {
                "files": 1,
                "additions": 3,
                "deletions": 1,
                "paths": ["src/lib.rs"],
                "test_files": [],
                "tests_changed": false
            },
            "gate": {
                "command": "cargo test",
                "passed": true,
                "skipped": false
            },
            "guard": {
                "ran": true,
                "passed": true,
                "errors": 0,
                "warnings": 0,
                "findings": []
            },
            "tests_changed": false,
            "review": {
                "open_comments": 0,
                "resolved_comments": 0,
                "viewed_files": 1,
                "total_files": 1
            },
            "confidence": {
                "level": "medium",
                "reasons": ["production code changed without test changes"]
            },
            "created_at": "2026-01-01T00:00:00Z",
            "content_hash": ""
        });
        let mut parsed: Receipt = serde_json::from_value(legacy_value.clone()).unwrap();
        parsed.seal();
        // Verify canonical hash matches what a legacy writer would compute (no new fields serialized).
        let mut legacy_with_hash = legacy_value;
        legacy_with_hash["content_hash"] = serde_json::Value::String(parsed.content_hash.clone());
        let raw_legacy_json = serde_json::to_string_pretty(&legacy_with_hash).unwrap();

        std::fs::create_dir_all(receipts_dir(&dir)).unwrap();
        std::fs::write(
            receipts_dir(&dir).join("rcpt_legacy000001.json"),
            raw_legacy_json,
        )
        .unwrap();

        let loaded = load_receipt(&dir, "rcpt_legacy000001").unwrap();
        assert!(loaded.context_hash.is_none());
        assert!(loaded.diff.diff_hash.is_none());
        assert!(loaded.gate.exit_code.is_none());
        assert!(loaded.gate.outcome.is_none());
        assert!(loaded.hash_ok());

        let v = verify_receipt(&dir, "rcpt_legacy000001", false).unwrap();
        assert!(v.valid, "{:?}", v.errors);
        assert!(v.hash_ok);
        assert_eq!(v.context_hash_ok, None);
        assert_eq!(v.diff_hash_ok, None);
        assert_eq!(v.gate_consistent, Some(true));

        std::fs::remove_dir_all(dir).ok();
    }
}
