//! `barkcli review queue` / `barkcli review next` — risk-ranked review order.
//!
//! A queue item is one card plus the best diff we can resolve for it: the
//! newest receipt's branch, then the newest agent session, then a `bark/<id>`
//! branch. If none of those exist the item is `Unknown` and sorts last; the
//! queue never invents a diff.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::agent::queue::TaskQueue;
use crate::agent::{list_sessions, Session};
use crate::code::metrics::compute_metrics;
use crate::code::tests::is_test_file;
use crate::guard::checks::is_documentation;
use crate::guard::diff::{diff_for_scope, DiffScope, DiffSet};
use crate::guard::{branch_scope_with_branches, default_base_branch, list_local_branches};
use crate::models::board::Board;
use crate::models::card::Card;
use crate::receipt::{self, builder, Receipt};
use crate::review_risk::{self, RiskAssessment, RiskFile, RiskInput, RiskTier};
use crate::storage::board_dir::find_project_root;
use crate::storage::board_file::read_board;
use crate::util::style;

#[derive(Debug, Clone, Serialize)]
pub struct QueueItem {
    pub card_id: String,
    pub title: String,
    pub column: String,
    pub branch: Option<String>,
    pub receipt_id: Option<String>,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
    pub risk: RiskAssessment,
    /// The last recorded acceptance-gate result for this card, when a receipt
    /// exists. `None` means no build receipt has been written yet, not that
    /// checks passed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<QueueChecks>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueChecks {
    /// The gate actually ran and passed. A skipped gate is never "passed".
    pub gate_passed: bool,
    pub gate_skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_command: Option<String>,
    pub guard_errors: u32,
    pub guard_warnings: u32,
    /// The receipt's content hash still matches its body.
    pub receipt_verified: bool,
    pub confidence: crate::receipt::ConfidenceLevel,
}

impl QueueChecks {
    fn from_receipt(receipt: &Receipt) -> Self {
        Self {
            gate_passed: receipt.gate.passed && !receipt.gate.skipped,
            gate_skipped: receipt.gate.skipped,
            gate_command: receipt.gate.command.clone(),
            guard_errors: receipt.guard.errors,
            guard_warnings: receipt.guard.warnings,
            receipt_verified: receipt.hash_ok(),
            confidence: receipt.confidence.level,
        }
    }
}

#[derive(Debug, Default)]
struct QueueArgs {
    board: Option<String>,
    all: bool,
    json: bool,
    limit: Option<usize>,
    next: bool,
}

impl QueueArgs {
    fn parse(args: &[String]) -> Result<Self> {
        let mut parsed = Self::default();
        let mut index = 0;
        while index < args.len() {
            match args[index].as_str() {
                "queue" => {}
                "next" => parsed.next = true,
                "--board" | "-b" => {
                    index += 1;
                    parsed.board = Some(
                        args.get(index)
                            .context("--board needs a board name")?
                            .clone(),
                    );
                }
                "--all" => parsed.all = true,
                "--json" => parsed.json = true,
                "--limit" => {
                    index += 1;
                    let raw = args.get(index).context("--limit needs a number")?;
                    parsed.limit = Some(
                        raw.parse()
                            .with_context(|| format!("invalid --limit `{raw}`"))?,
                    );
                }
                other if other.starts_with('-') => bail!("unknown review queue flag `{other}`"),
                other => bail!("unexpected review queue argument `{other}`"),
            }
            index += 1;
        }
        Ok(parsed)
    }
}

pub fn run(args: &[String]) -> Result<()> {
    let parsed = QueueArgs::parse(args)?;
    let board_name = crate::cli::resolve_board(parsed.board.as_deref())?;
    let board =
        read_board(&board_name).with_context(|| format!("board `{board_name}` not found"))?;
    let root = find_project_root()?;

    let mut items = build_queue(&root, &board, &board_name, parsed.all)?;
    if let Some(limit) = parsed.limit {
        items.truncate(limit);
    }

    if parsed.next {
        let selected = pick_next(&items);
        if parsed.json {
            println!("{}", serde_json::to_string_pretty(&selected)?);
        } else {
            render_next(selected);
        }
        return Ok(());
    }

    if parsed.json {
        println!("{}", serde_json::to_string_pretty(&items)?);
    } else {
        render_queue(&items);
    }
    Ok(())
}

/// Build the risk-ranked queue for `board`. Shared by the CLI, the MCP server,
/// and the HTTP server so every surface reports the same order.
pub fn build_queue(
    root: &Path,
    board: &Board,
    board_name: &str,
    include_doing: bool,
) -> Result<Vec<QueueItem>> {
    let matching_cards: Vec<&Card> = board
        .cards
        .iter()
        .filter(|card| card.column == "review" || (include_doing && card.column == "doing"))
        .collect();
    if matching_cards.is_empty() {
        return Ok(Vec::new());
    }

    let queue = load_tasks(root, board_name);
    let sessions = list_sessions().unwrap_or_default();
    let latest_receipts = receipt::latest_receipts_by_card(root).unwrap_or_default();
    let local_branches = list_local_branches(root);
    let mut items = Vec::with_capacity(matching_cards.len());

    for card in matching_cards {
        let latest = latest_receipts.get(&card.id);
        let task_ids: HashSet<String> = queue
            .tasks
            .iter()
            .filter(|task| task.card_id == card.id)
            .map(|task| task.id.clone())
            .collect();
        let branch = resolve_branch(card, latest, &sessions, &task_ids, &local_branches);

        let mut item = QueueItem {
            card_id: card.id.clone(),
            title: card.title.clone(),
            column: card.column.clone(),
            branch: branch.clone(),
            receipt_id: latest.map(|receipt| receipt.id.clone()),
            files: 0,
            additions: 0,
            deletions: 0,
            risk: RiskAssessment {
                score: 0,
                tier: RiskTier::Unknown,
                reasons: Vec::new(),
            },
            checks: latest.map(QueueChecks::from_receipt),
        };

        if let Some(branch) = branch {
            let base = default_base_branch(&local_branches, &branch);
            let fast_scope = DiffScope::Range(format!("{base}...{branch}"));
            let diff = diff_for_scope(root, &fast_scope).or_else(|_| {
                let fallback = branch_scope_with_branches(root, &branch, &local_branches)?;
                diff_for_scope(root, &fallback)
            });
            if let Ok(diff) = diff {
                let (files, additions, deletions) = diff.stats();
                item.files = files;
                item.additions = additions;
                item.deletions = deletions;
                item.risk = risk_for_diff(&diff);
            }
        }

        items.push(item);
    }

    sort_items(&mut items);
    Ok(items)
}

fn load_tasks(root: &Path, board_name: &str) -> TaskQueue {
    let path = root
        .join(".board")
        .join("tasks")
        .join(format!("{board_name}.json"));
    TaskQueue::load(&path).unwrap_or_default()
}

fn resolve_branch(
    card: &Card,
    receipt: Option<&Receipt>,
    sessions: &[Session],
    task_ids: &HashSet<String>,
    local_branches: &HashSet<String>,
) -> Option<String> {
    if let Some(branch) = receipt.and_then(|receipt| receipt.workspace.branch.clone()) {
        return Some(branch);
    }

    let mut matching: Vec<&Session> = sessions
        .iter()
        .filter(|session| session.branch.is_some())
        .filter(|session| {
            session
                .task_id
                .as_ref()
                .map(|task| task_ids.contains(task))
                .unwrap_or(false)
        })
        .collect();
    matching.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    if let Some(branch) = matching.first().and_then(|session| session.branch.clone()) {
        return Some(branch);
    }

    for candidate in [format!("bark/{}", card.id), card.id.clone()] {
        if local_branches.contains(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn risk_for_diff(diff: &DiffSet) -> RiskAssessment {
    let evidence = builder::diff_evidence(diff);
    let production_changed = diff
        .files
        .iter()
        .any(|file| !is_test_file(&file.path) && !is_documentation(&file.path));
    let files = diff
        .files
        .iter()
        .map(|file| RiskFile {
            path: file.path.clone(),
            additions: file.additions,
            deletions: file.deletions,
            cyclomatic: diff
                .content(&file.path)
                .map(|content| compute_metrics(&file.path, content).complexity.cyclomatic)
                .unwrap_or(0),
            touches_public_api: file.added.iter().any(|line| is_public_api_line(&line.text)),
        })
        .collect();

    review_risk::assess(&RiskInput {
        files,
        production_changed,
        tests_changed: evidence.tests_changed,
    })
}

fn is_public_api_line(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("pub fn ")
        || trimmed.starts_with("pub async fn ")
        || trimmed.starts_with("pub struct ")
        || trimmed.starts_with("pub enum ")
        || trimmed.starts_with("pub trait ")
        || trimmed.starts_with("export ")
}

fn sort_items(items: &mut [QueueItem]) {
    items.sort_by(|a, b| {
        b.risk
            .tier
            .rank()
            .cmp(&a.risk.tier.rank())
            .then_with(|| b.risk.score.cmp(&a.risk.score))
            .then_with(|| a.card_id.cmp(&b.card_id))
    });
}

fn pick_next(items: &[QueueItem]) -> Option<&QueueItem> {
    items
        .iter()
        .find(|item| item.risk.tier != RiskTier::Skim && item.risk.tier != RiskTier::Unknown)
        .or_else(|| {
            items
                .iter()
                .find(|item| item.risk.tier != RiskTier::Unknown)
        })
        .or_else(|| items.first())
}

fn render_queue(items: &[QueueItem]) {
    if items.is_empty() {
        println!("{} no cards in review", style::muted("review queue:"));
        println!("  move one with `barkcli move <id> review`, or pass --all to include doing");
        return;
    }

    let must = items
        .iter()
        .filter(|item| item.risk.tier == RiskTier::Must)
        .count();
    let should = items
        .iter()
        .filter(|item| item.risk.tier == RiskTier::Should)
        .count();
    let skim = items
        .iter()
        .filter(|item| item.risk.tier == RiskTier::Skim)
        .count();
    let unknown = items
        .iter()
        .filter(|item| item.risk.tier == RiskTier::Unknown)
        .count();
    println!(
        "{} {} card(s) — {} must, {} should, {} skim, {} unknown",
        style::accent("review queue:"),
        items.len(),
        style::err(&must.to_string()),
        style::warn(&should.to_string()),
        style::muted(&skim.to_string()),
        style::muted(&unknown.to_string()),
    );
    println!();

    for item in items {
        let tier = match item.risk.tier {
            RiskTier::Must => style::err("MUST"),
            RiskTier::Should => style::warn("SHOULD"),
            RiskTier::Skim => style::muted("SKIM"),
            RiskTier::Unknown => style::muted("UNKNOWN"),
        };
        let branch = item.branch.as_deref().unwrap_or("—");
        println!(
            "{:<8} {:>3}  {:<22} {:<34} {:<20} {}",
            tier,
            item.risk.score,
            truncate(&item.card_id, 22),
            truncate(&item.title, 34),
            truncate(branch, 20),
            format!("{}f +{} -{}", item.files, item.additions, item.deletions),
        );
        if let Some(reason) = item.risk.reasons.first() {
            println!(
                "         └─ {} (+{}) {}",
                reason.signal, reason.points, reason.detail
            );
        }
    }
}

fn render_next(item: Option<&QueueItem>) {
    let Some(item) = item else {
        println!("{} no cards to review", style::muted("review next:"));
        return;
    };

    println!(
        "{} {} — {}",
        style::accent("review next:"),
        style::strong(&item.card_id),
        item.title
    );
    println!("  risk: {} ({})", item.risk.tier.as_str(), item.risk.score);
    if let Some(branch) = &item.branch {
        println!("  branch: {branch}");
    }
    if let Some(receipt_id) = &item.receipt_id {
        println!("  receipt: {receipt_id}");
    }
    println!(
        "  diff: {} files, +{} -{}",
        item.files, item.additions, item.deletions
    );
    if item.risk.reasons.is_empty() {
        println!("  why: no risk signals — skim it");
    } else {
        println!("  why:");
        for reason in &item.risk.reasons {
            println!(
                "    {:<14} +{:<2} {}",
                reason.signal, reason.points, reason.detail
            );
        }
    }
    if item.risk.tier == RiskTier::Skim {
        println!("  note: nothing high-risk is waiting; this is the lowest-risk item");
    }
    println!("  review:");
    println!("    barkcli receipt show {}", item.card_id);
    println!("    barkcli review {}", item.card_id);
    if let Some(branch) = &item.branch {
        println!("    git diff {branch}");
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review_risk::{RiskAssessment, RiskReason, RiskTier};

    fn item(id: &str, tier: RiskTier, score: u32) -> QueueItem {
        QueueItem {
            card_id: id.into(),
            title: format!("Card {id}"),
            column: "review".into(),
            branch: Some(format!("feat/{id}")),
            receipt_id: None,
            files: 1,
            additions: 1,
            deletions: 0,
            risk: RiskAssessment {
                score,
                tier,
                reasons: vec![RiskReason {
                    signal: "security".into(),
                    points: score,
                    detail: "test".into(),
                }],
            },
            checks: None,
        }
    }

    #[test]
    fn queue_sorts_must_before_skim() {
        let mut items = vec![
            item("skim", RiskTier::Skim, 10),
            item("must", RiskTier::Must, 80),
            item("should", RiskTier::Should, 50),
            item("unknown", RiskTier::Unknown, 0),
        ];
        sort_items(&mut items);
        let order: Vec<&str> = items.iter().map(|item| item.card_id.as_str()).collect();
        assert_eq!(order, vec!["must", "should", "skim", "unknown"]);
    }

    #[test]
    fn queue_marks_unknown_without_branch() {
        let mut unknown = item("no-branch", RiskTier::Unknown, 0);
        unknown.branch = None;
        assert_eq!(unknown.risk.tier, RiskTier::Unknown);
        assert!(unknown.branch.is_none());
    }

    #[test]
    fn next_skips_skim_when_possible() {
        let items = vec![
            item("skim", RiskTier::Skim, 10),
            item("should", RiskTier::Should, 50),
        ];
        assert_eq!(
            pick_next(&items).map(|item| item.card_id.as_str()),
            Some("should")
        );
    }

    #[test]
    fn next_falls_back_to_skim_then_unknown() {
        let skim_only = vec![item("skim", RiskTier::Skim, 10)];
        assert_eq!(
            pick_next(&skim_only).map(|item| item.card_id.as_str()),
            Some("skim")
        );
        let unknown_only = vec![item("unknown", RiskTier::Unknown, 0)];
        assert_eq!(
            pick_next(&unknown_only).map(|item| item.card_id.as_str()),
            Some("unknown")
        );
    }

    #[test]
    fn empty_queue_has_no_next() {
        assert!(pick_next(&[]).is_none());
    }

    #[test]
    fn public_api_lines_are_detected() {
        assert!(is_public_api_line("pub fn login() {"));
        assert!(is_public_api_line("    pub struct User;"));
        assert!(is_public_api_line("export function login() {"));
        assert!(!is_public_api_line("fn private() {"));
        assert!(!is_public_api_line("const x = 1;"));
    }

    #[test]
    fn parses_queue_flags() {
        let args = vec![
            "queue".to_string(),
            "--all".to_string(),
            "--limit".to_string(),
            "5".to_string(),
            "--json".to_string(),
        ];
        let parsed = QueueArgs::parse(&args).unwrap();
        assert!(parsed.all);
        assert!(parsed.json);
        assert_eq!(parsed.limit, Some(5));
        assert!(!parsed.next);
    }

    #[test]
    fn build_queue_uses_single_pass_receipts_and_batched_git_reads() {
        use crate::receipt::{
            AgentEvidence, Confidence, ConfidenceLevel, DiffEvidence, GateEvidence, GuardEvidence,
            ReviewEvidence, WorkspaceEvidence, RECEIPT_VERSION,
        };
        use chrono::Utc;
        use std::fs;

        let dir = std::env::temp_dir().join(format!(
            "bark_review_queue_opt_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();

        let run_git = |args: &[&str]| {
            let out = crate::util::git::git_command()
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        run_git(&["init", "-q", "-b", "main"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        fs::write(dir.join(".gitignore"), ".board/\n").unwrap();
        fs::write(dir.join("base.rs"), "pub fn base() {}\n").unwrap();
        fs::write(dir.join("obsolete.rs"), "fn old() {}\n").unwrap();
        fs::write(dir.join("img.bin"), b"\x00\x01\x02").unwrap();
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "init"]);

        let mut board = Board::new("work");

        let card_count = 4usize;
        let base_time = Utc::now();
        for idx in 0..card_count {
            let card_id = format!("card-{idx}");
            let branch = if idx < 2 {
                format!("feat/{card_id}")
            } else {
                format!("bark/{card_id}")
            };

            run_git(&["checkout", "-q", "-b", &branch, "main"]);
            for f in 0..4 {
                fs::write(
                    dir.join(format!("mod_{idx}_{f}.rs")),
                    format!("pub fn handler_{idx}_{f}(x: i32) -> i32 {{ if x > 0 {{ x }} else {{ 0 }} }}\n"),
                )
                .unwrap();
            }
            if idx == 0 {
                fs::remove_file(dir.join("obsolete.rs")).unwrap();
                fs::write(dir.join("img.bin"), b"\x00\x09\x08").unwrap();
            }
            run_git(&["add", "-A"]);
            run_git(&["commit", "-q", "-m", &format!("work {idx}")]);
            run_git(&["checkout", "-q", "main"]);

            // Save 2 receipts per card (R = 8 total); first 2 cards resolve branch via receipt,
            // next 2 cards resolve branch via `bark/<id>` local branch lookup.
            for rev_i in 0..2 {
                let mut rcpt = Receipt {
                    version: RECEIPT_VERSION,
                    id: format!("rcpt_card{idx}_v{rev_i:02}"),
                    card_id: card_id.clone(),
                    task_id: None,
                    run_id: None,
                    thread_id: None,
                    context_hash: None,
                    context_manifest_id: None,
                    intent: format!("Card {idx}"),
                    agent: AgentEvidence::default(),
                    workspace: WorkspaceEvidence {
                        branch: if idx < 2 { Some(branch.clone()) } else { None },
                        ..WorkspaceEvidence::default()
                    },
                    diff: DiffEvidence::default(),
                    gate: GateEvidence {
                        command: Some("cargo test".into()),
                        passed: true,
                        skipped: false,
                        ..GateEvidence::default()
                    },
                    guard: GuardEvidence::default(),
                    tests_changed: false,
                    review: ReviewEvidence::default(),
                    confidence: Confidence {
                        level: ConfidenceLevel::High,
                        reasons: Vec::new(),
                    },
                    created_at: base_time + chrono::Duration::seconds((rev_i as i64) * 10),
                    content_hash: String::new(),
                };
                rcpt.seal();
                receipt::save_receipt(&dir, rcpt).unwrap();
            }

            board
                .cards
                .push(Card::new(card_id, format!("Card {idx}"), "review"));
        }

        // Also add a card with no branch and no receipt.
        board
            .cards
            .push(Card::new("card-nobranch", "No branch card", "doing"));

        receipt::reset_receipt_parse_count();
        crate::util::git::reset_git_spawn_count();

        let items = build_queue(&dir, &board, "work", true).unwrap();

        // R = 8 receipts parsed exactly once (not C * R = 40).
        assert_eq!(receipt::receipt_parse_count(), 8);
        // 1 (`for-each-ref`) + 2 * 4 (`git diff` + `git cat-file --batch` per branched card) = 9.
        // The unbranched card adds 0 git spawns.
        assert_eq!(crate::util::git::git_spawn_count(), 1 + 2 * card_count);

        assert_eq!(items.len(), card_count + 1);
        for idx in 0..card_count {
            let item = items
                .iter()
                .find(|it| it.card_id == format!("card-{idx}"))
                .unwrap();
            assert_eq!(item.receipt_id.as_deref(), Some(format!("rcpt_card{idx}_v01").as_str()));
            assert!(item.checks.as_ref().unwrap().gate_passed);
            assert!(item.checks.as_ref().unwrap().receipt_verified);
            if idx == 0 {
                // 4 added + 1 deleted + 1 binary = 6 changed files
                assert_eq!(item.files, 6);
            } else {
                assert_eq!(item.files, 4);
            }
            assert!(item.additions >= 4);
            assert_ne!(item.risk.tier, RiskTier::Unknown);
        }

        let last = items.last().unwrap();
        assert_eq!(last.card_id, "card-nobranch");
        assert_eq!(last.risk.tier, RiskTier::Unknown);
        assert!(last.branch.is_none());

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn build_queue_matches_baseline_json_and_reduces_latency_and_spawns() {
        use crate::receipt::{
            AgentEvidence, Confidence, ConfidenceLevel, DiffEvidence, GateEvidence, GuardEvidence,
            ReviewEvidence, WorkspaceEvidence, RECEIPT_VERSION,
        };
        use chrono::Utc;
        use std::fs;
        use std::time::Instant;

        let dir = std::env::temp_dir().join(format!(
            "bark_review_queue_bench_{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();

        let run_git = |args: &[&str]| {
            let out = crate::util::git::git_command()
                .arg("-C")
                .arg(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };

        // Use `master` (second candidate after `main`) to exercise default base probing too.
        run_git(&["init", "-q", "-b", "master"]);
        run_git(&["config", "user.email", "test@example.com"]);
        run_git(&["config", "user.name", "Test"]);
        fs::write(dir.join(".gitignore"), ".board/\n").unwrap();
        fs::write(dir.join("base.rs"), "pub fn base() {}\n").unwrap();
        fs::write(dir.join("deleted.rs"), "fn gone() {}\n").unwrap();
        fs::write(dir.join("asset.bin"), b"\x00\x01\x02").unwrap();
        run_git(&["add", "-A"]);
        run_git(&["commit", "-q", "-m", "init"]);

        let mut board = Board::new("bench");
        let card_count = 6usize;
        let files_per_card = 6usize;
        let receipts_per_card = 3usize;
        let base_time = Utc::now();

        for idx in 0..card_count {
            let card_id = format!("card-{idx:02}");
            let branch = format!("bark/{card_id}");
            run_git(&["checkout", "-q", "-b", &branch, "master"]);
            for f in 0..files_per_card {
                fs::write(
                    dir.join(format!("src_{idx}_{f}.rs")),
                    format!(
                        "pub fn fn_{idx}_{f}(n: i32) -> i32 {{ if n > 1 {{ n * 2 }} else {{ n }} }}\n"
                    ),
                )
                .unwrap();
            }
            if idx == 0 {
                fs::remove_file(dir.join("deleted.rs")).unwrap();
                fs::write(dir.join("asset.bin"), b"\x00\x05\x06").unwrap();
            }
            run_git(&["add", "-A"]);
            run_git(&["commit", "-q", "-m", &format!("card {idx}")]);
            run_git(&["checkout", "-q", "master"]);

            for r in 0..receipts_per_card {
                let mut rcpt = Receipt {
                    version: RECEIPT_VERSION,
                    id: format!("rcpt_bench_{idx:02}_{r:02}"),
                    card_id: card_id.clone(),
                    task_id: None,
                    run_id: None,
                    thread_id: None,
                    context_hash: None,
                    context_manifest_id: None,
                    intent: format!("Bench card {idx}"),
                    agent: AgentEvidence::default(),
                    workspace: WorkspaceEvidence {
                        branch: if idx % 2 == 0 {
                            Some(branch.clone())
                        } else {
                            None
                        },
                        ..WorkspaceEvidence::default()
                    },
                    diff: DiffEvidence::default(),
                    gate: GateEvidence {
                        command: Some("cargo test".into()),
                        passed: true,
                        skipped: false,
                        ..GateEvidence::default()
                    },
                    guard: GuardEvidence::default(),
                    tests_changed: false,
                    review: ReviewEvidence::default(),
                    confidence: Confidence {
                        level: ConfidenceLevel::High,
                        reasons: Vec::new(),
                    },
                    created_at: base_time + chrono::Duration::seconds((r as i64) * 5),
                    content_hash: String::new(),
                };
                rcpt.seal();
                receipt::save_receipt(&dir, rcpt).unwrap();
            }

            board
                .cards
                .push(Card::new(card_id, format!("Bench card {idx}"), "review"));
        }

        // Write board file to benchmark `/api/review/count` board-only path.
        let board_path = dir.join("bench.board");
        fs::write(&board_path, serde_yaml::to_string(&board).unwrap()).unwrap();

        // Baseline simulation: per-card `list_receipts`, per-card `rev-parse` branch probe,
        // `branch_scope` (`merge-base`), `has_head`, `git diff`, and per-file `git show`.
        receipt::reset_receipt_parse_count();
        crate::util::git::reset_git_spawn_count();
        let baseline_start = Instant::now();
        let mut baseline_items = Vec::new();
        for card in board.cards.iter().filter(|c| c.column == "review") {
            let receipts = receipt::list_receipts(&dir, Some(&card.id)).unwrap_or_default();
            let latest = receipts.first();
            let branch = latest
                .and_then(|r| r.workspace.branch.clone())
                .or_else(|| {
                    let candidate = format!("bark/{}", card.id);
                    let ok = crate::util::git::git_command()
                        .arg("-C")
                        .arg(&dir)
                        .args([
                            "rev-parse",
                            "--verify",
                            "--quiet",
                            &format!("{candidate}^{{commit}}"),
                        ])
                        .status()
                        .map(|s| s.success())
                        .unwrap_or(false);
                    ok.then_some(candidate)
                });
            let mut item = QueueItem {
                card_id: card.id.clone(),
                title: card.title.clone(),
                column: card.column.clone(),
                branch: branch.clone(),
                receipt_id: latest.map(|r| r.id.clone()),
                files: 0,
                additions: 0,
                deletions: 0,
                risk: RiskAssessment {
                    score: 0,
                    tier: RiskTier::Unknown,
                    reasons: Vec::new(),
                },
                checks: latest.map(QueueChecks::from_receipt),
            };
            if let Some(branch) = branch {
                let scope = crate::guard::branch_scope(&dir, &branch).unwrap();
                // Baseline `has_head` + `git diff` + per-file `git show`
                let _ = crate::util::git::git_command()
                    .arg("-C")
                    .arg(&dir)
                    .args(["rev-parse", "--verify", "HEAD"])
                    .output();
                let diff_out = crate::util::git::git_command()
                    .arg("-C")
                    .arg(&dir)
                    .args(["diff", "-U0", "--no-color", "--find-renames"])
                    .arg(scope.label())
                    .arg("--")
                    .output()
                    .unwrap();
                let diff_files =
                    crate::guard::diff::parse_unified_diff(&String::from_utf8_lossy(&diff_out.stdout));
                let mut contents = std::collections::HashMap::new();
                for f in &diff_files {
                    if f.status == crate::guard::FileStatus::Deleted
                        || f.status == crate::guard::FileStatus::Binary
                    {
                        continue;
                    }
                    let spec = format!("{branch}:{}", f.path);
                    let out = crate::util::git::git_command()
                        .arg("-C")
                        .arg(&dir)
                        .args(["show", &spec])
                        .output()
                        .unwrap();
                    if out.status.success() {
                        if let Ok(s) = String::from_utf8(out.stdout) {
                            contents.insert(f.path.clone(), s);
                        }
                    }
                }
                let diff = DiffSet {
                    base: scope.label(),
                    head: branch,
                    files: diff_files,
                    contents,
                };
                let (files, additions, deletions) = diff.stats();
                item.files = files;
                item.additions = additions;
                item.deletions = deletions;
                item.risk = risk_for_diff(&diff);
            }
            baseline_items.push(item);
        }
        sort_items(&mut baseline_items);
        let baseline_elapsed = baseline_start.elapsed();
        let baseline_receipts = receipt::receipt_parse_count();
        let baseline_git = crate::util::git::git_spawn_count();

        // Optimized `build_queue`
        receipt::reset_receipt_parse_count();
        crate::util::git::reset_git_spawn_count();
        let opt_start = Instant::now();
        let opt_items = build_queue(&dir, &board, "bench", true).unwrap();
        let opt_elapsed = opt_start.elapsed();
        let opt_receipts = receipt::receipt_parse_count();
        let opt_git = crate::util::git::git_spawn_count();

        // Count-only path (no receipts, no git)
        receipt::reset_receipt_parse_count();
        crate::util::git::reset_git_spawn_count();
        let count_start = Instant::now();
        let parsed: Board =
            serde_yaml::from_str(&fs::read_to_string(&board_path).unwrap()).unwrap();
        let count = parsed
            .cards
            .iter()
            .filter(|c| c.column == "review" || c.column == "doing")
            .count();
        let count_elapsed = count_start.elapsed();
        assert_eq!(count, opt_items.len());
        assert_eq!(receipt::receipt_parse_count(), 0);
        assert_eq!(crate::util::git::git_spawn_count(), 0);

        // Exact JSON parity between baseline and optimized QueueItems
        assert_eq!(
            serde_json::to_value(&opt_items).unwrap(),
            serde_json::to_value(&baseline_items).unwrap()
        );

        let total_receipts = card_count * receipts_per_card;
        assert_eq!(baseline_receipts, card_count * total_receipts);
        assert_eq!(opt_receipts, total_receipts);
        assert_eq!(opt_git, 1 + 2 * card_count);
        assert!(baseline_git >= card_count * (3 + files_per_card));
        assert!(
            opt_elapsed < baseline_elapsed,
            "expected optimized ({opt_elapsed:?}) < baseline ({baseline_elapsed:?})"
        );
        assert!(
            count_elapsed < opt_elapsed,
            "expected count ({count_elapsed:?}) < optimized ({opt_elapsed:?})"
        );

        eprintln!(
            "BENCHMARK ({card_count} cards, {total_receipts} receipts, {files_per_card} files/card): \
             baseline={baseline_elapsed:?} (receipts={baseline_receipts}, git={baseline_git}) | \
             optimized={opt_elapsed:?} (receipts={opt_receipts}, git={opt_git}) | \
             count={count_elapsed:?} (receipts=0, git=0)"
        );

        fs::remove_dir_all(&dir).ok();
    }
}
