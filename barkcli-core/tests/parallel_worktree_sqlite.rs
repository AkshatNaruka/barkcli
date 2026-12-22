//! Integration and concurrency tests for:
//! 1. Parallel git worktree isolation, locking, RAII cleanup, path containment,
//!    and stale/orphan pruning recovery.
//! 2. Event-sourced SQLite WAL + busy_timeout durability under multi-connection
//!    writer/reader contention, strict run/step transition invariants, and
//!    deterministic projection replay.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use chrono::{TimeZone, Utc};

use barkcli_core::agent::worktree::lifecycle::{
    load_status_at, record_acquire_at, record_status_at, WorktreeStatus,
};
use barkcli_core::agent::worktree::{
    acquire_unique_worktree_at, acquire_worktree_at, is_managed_worktree, is_managed_worktree_in,
    list_worktrees_in, prune_stale_worktrees_at, release_worktree_at, WorktreeGuard,
    MAX_CONCURRENT_WORKTREES,
};
use barkcli_core::event_sourced::command::{CommandId, ReceiptStatus};
use barkcli_core::event_sourced::domain::{
    BarkOrchestrator, CancelCardRunCommand, CompleteCardRunCommand, CreateCardCommand,
    FailCardRunCommand, InterruptCardRunCommand, MarkRunStartedCommand, RecordGateCommand,
    StartCardRunCommand, TransitionStepCommand,
};
use barkcli_core::event_sourced::event::NewEvent;
use barkcli_core::event_sourced::lifecycle::{
    merge_authorized, phase_from_events, run_phase_from_events, step_phase_from_events, RunPhase,
    StepPhase,
};
use barkcli_core::event_sourced::orchestrator::Dispatcher;
use barkcli_core::event_sourced::projection::{
    BoardStatsProjection, CardProjection, ProjectionRunner, RunProjection,
};
use barkcli_core::event_sourced::store::{
    EventStore, SqliteEventStore, DEFAULT_BUSY_TIMEOUT_MS,
};
use barkcli_core::event_sourced::EventSourcedError;
use barkcli_core::runtime::event::{RunRecord, RunStatus, StartRun};
use barkcli_core::runtime::RuntimeStore;

fn sh(dir: &Path, program: &str, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| panic!("{program} {args:?} failed to spawn: {e}"));
    assert!(
        out.status.success(),
        "{program} {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn temp_git_repo(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "bark-parallel-wt-{tag}-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&root).unwrap();
    sh(&root, "git", &["init", "-q"]);
    sh(&root, "git", &["config", "user.email", "tests@bark.local"]);
    sh(&root, "git", &["config", "user.name", "Bark Tests"]);
    sh(&root, "git", &["config", "commit.gpgsign", "false"]);
    std::fs::write(root.join("README.md"), "init\n").unwrap();
    sh(&root, "git", &["add", "."]);
    sh(&root, "git", &["commit", "-q", "-m", "init"]);
    std::fs::create_dir_all(root.join(".board")).unwrap();
    root
}

fn at(second: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, second).unwrap()
}

// ============================================================================
// 1. Git Worktree Isolation, Concurrency & Lifecycle Safety
// ============================================================================

#[test]
fn parallel_unique_worktree_provisioning_commits_and_cleanup() {
    let root = temp_git_repo("provision");
    let workers = 6usize;
    assert!(workers <= MAX_CONCURRENT_WORKTREES);
    let barrier = Arc::new(Barrier::new(workers));

    let mut handles = Vec::new();
    for worker_id in 0..workers {
        let root = root.clone();
        let barrier = barrier.clone();
        handles.push(thread::spawn(move || {
            barrier.wait();
            let (slug, wt_path) = acquire_unique_worktree_at(&root, "parallel-agent")
                .expect("concurrent worktree acquisition must succeed");
            assert!(wt_path.exists());
            assert!(is_managed_worktree_in(&root, &wt_path));

            // Mutate isolated worktree and commit on its branch.
            let filename = format!("worker-{worker_id}.txt");
            std::fs::write(wt_path.join(&filename), format!("from worker {worker_id}\n")).unwrap();
            sh(&wt_path, "git", &["add", &filename]);
            sh(
                &wt_path,
                "git",
                &["commit", "-q", "-m", &format!("worker {worker_id}")],
            );

            let branch = sh(&wt_path, "git", &["branch", "--show-current"]);
            assert_eq!(branch, format!("bark/{slug}"));

            // Wait until all workers have active isolated worktrees before tearing down.
            barrier.wait();

            release_worktree_at(&root, &slug, true).expect("concurrent release must succeed");
            (slug, wt_path)
        }));
    }

    let mut slugs = HashSet::new();
    let mut paths = HashSet::new();
    for h in handles {
        let (slug, path) = h.join().expect("worker panicked");
        assert!(slugs.insert(slug), "duplicate worktree slug allocated");
        assert!(paths.insert(path.clone()), "duplicate worktree path allocated");
        assert!(!path.exists(), "worktree directory was not cleaned up");
    }

    // Zero managed worktrees and zero leftover bark/* branches remain.
    let remaining_wt: Vec<_> = list_worktrees_in(&root)
        .unwrap()
        .into_iter()
        .filter(|(p, _, _)| is_managed_worktree_in(&root, Path::new(p)))
        .collect();
    assert!(remaining_wt.is_empty(), "leftover managed worktrees: {remaining_wt:?}");

    let branches = sh(&root, "git", &["branch", "--list", "bark/*"]);
    assert!(branches.is_empty(), "leftover bark branches: {branches}");

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn concurrent_same_slug_acquire_allows_exactly_one_winner() {
    let root = temp_git_repo("same-slug");
    let workers = 5usize;
    let barrier = Arc::new(Barrier::new(workers));
    let winners = Arc::new(AtomicUsize::new(0));

    let mut handles = Vec::new();
    for _ in 0..workers {
        let root = root.clone();
        let barrier = barrier.clone();
        let winners = winners.clone();
        handles.push(thread::spawn(move || {
            barrier.wait();
            if acquire_worktree_at(&root, "contended-task").is_ok() {
                winners.fetch_add(1, Ordering::SeqCst);
            }
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    assert_eq!(
        winners.load(Ordering::SeqCst),
        1,
        "exactly one worker may acquire a contended slug"
    );
    release_worktree_at(&root, "contended-task", true).unwrap();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn worktree_guard_cleans_up_on_drop_and_respects_preserve() {
    let root = temp_git_repo("guard");

    // Unpreserved guard with delete_branch_on_drop cleans up automatically.
    let dropped_path;
    let dropped_slug;
    {
        let guard = WorktreeGuard::acquire_unique_at(&root, "fail-fast")
            .unwrap()
            .with_delete_branch_on_drop(true);
        dropped_path = guard.path.clone();
        dropped_slug = guard.slug.clone();
        assert!(dropped_path.exists());
    }
    assert!(!dropped_path.exists(), "dropped guard must remove worktree");
    let branch_after_drop = sh(&root, "git", &["branch", "--list", &format!("bark/{dropped_slug}")]);
    assert!(branch_after_drop.is_empty(), "dropped guard must delete branch when configured");

    // Preserved guard keeps worktree alive on drop.
    let kept_path;
    let kept_slug;
    {
        let mut guard = WorktreeGuard::acquire_unique_at(&root, "keep-me").unwrap();
        kept_path = guard.path.clone();
        kept_slug = guard.slug.clone();
        guard.preserve();
    }
    assert!(kept_path.exists(), "preserved guard must keep worktree");
    release_worktree_at(&root, &kept_slug, true).unwrap();
    assert!(!kept_path.exists());

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn worktree_path_containment_and_symlink_escape_guards() {
    let root = temp_git_repo("containment");
    let outside = std::env::temp_dir().join(format!(
        "bark-outside-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&outside).unwrap();
    let sentinel = outside.join("precious.txt");
    std::fs::write(&sentinel, "do not delete\n").unwrap();

    // Traversal strings are rejected everywhere.
    assert!(!is_managed_worktree("/foo/.board/worktrees/../../etc/passwd"));
    assert!(!is_managed_worktree("/foo/.board/worktrees"));
    assert!(is_managed_worktree("/foo/.board/worktrees/task-1"));
    assert!(acquire_worktree_at(&root, "../outside").is_err());
    assert!(release_worktree_at(&root, "../outside", true).is_err());

    // A symlink inside .board/worktrees pointing outside must NEVER be followed or deleted.
    #[cfg(unix)]
    {
        let wt_root = root.join(".board").join("worktrees");
        std::fs::create_dir_all(&wt_root).unwrap();
        let symlink_path = wt_root.join("escape-link");
        std::os::unix::fs::symlink(&outside, &symlink_path).unwrap();

        assert!(
            acquire_worktree_at(&root, "escape-link").is_err(),
            "acquire must refuse symlink inside worktree root"
        );
        assert!(
            release_worktree_at(&root, "escape-link", true).is_err(),
            "release must refuse symlink inside worktree root"
        );
        let pruned = prune_stale_worktrees_at(&root).unwrap();
        assert_eq!(pruned, 0, "prune must skip symlinks");
        assert!(sentinel.exists(), "outside directory must remain completely untouched");
    }

    std::fs::remove_dir_all(&outside).ok();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn prune_stale_worktrees_recovers_orphans_and_terminal_runs_while_keeping_live() {
    let root = temp_git_repo("prune");

    // 1. Live worktree that must NOT be pruned.
    let live_path = acquire_worktree_at(&root, "live-agent").unwrap();
    assert!(live_path.exists());

    // 2. Unregistered orphan directory + orphan branch left by a crash.
    let orphan_dir = root.join(".board").join("worktrees").join("crashed-orphan");
    std::fs::create_dir_all(&orphan_dir).unwrap();
    std::fs::write(orphan_dir.join("partial.txt"), "junk").unwrap();
    sh(&root, "git", &["branch", "bark/crashed-orphan"]);

    // 3. Registered worktree attached to a Merged run record -> stale terminal.
    let merged_path = acquire_worktree_at(&root, "merged-agent").unwrap();
    let store = RuntimeStore::from_project_root(&root).unwrap();
    let mut run = RunRecord::new(&StartRun {
        run_id: "run_merged_1".into(),
        thread_id: "card-1".into(),
        card_id: "card-1".into(),
        prompt: "done".into(),
        cwd: merged_path.to_string_lossy().to_string(),
        provider: "fake".into(),
        model: None,
        role: None,
        agent_id: None,
        permission_mode: "auto".into(),
        provider_session_id: None,
        raw_log_path: None,
    });
    run.worktree = Some(merged_path.to_string_lossy().to_string());
    run.branch = Some("bark/merged-agent".into());
    run.status = RunStatus::Merged;
    store.save_run(&run).unwrap();

    let pruned = prune_stale_worktrees_at(&root).unwrap();
    assert_eq!(pruned, 2, "must prune both the orphan dir and the merged run worktree");
    assert!(!orphan_dir.exists(), "orphan directory must be removed");
    assert!(!merged_path.exists(), "merged run worktree must be removed");
    assert!(
        sh(&root, "git", &["branch", "--list", "bark/crashed-orphan"]).is_empty(),
        "orphan branch must be deleted"
    );
    assert!(live_path.exists(), "live worktree must remain untouched");

    release_worktree_at(&root, "live-agent", true).unwrap();
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn concurrent_lifecycle_status_updates_never_lose_entries() {
    let root = temp_git_repo("status-lock");
    let board_dir = root.join(".board");
    let workers = 8usize;
    let barrier = Arc::new(Barrier::new(workers));

    let mut handles = Vec::new();
    for i in 0..workers {
        let board_dir = board_dir.clone();
        let barrier = barrier.clone();
        handles.push(thread::spawn(move || {
            barrier.wait();
            let slug = format!("worker-{i}");
            let path = board_dir.join("worktrees").join(&slug);
            record_acquire_at(
                &board_dir,
                &slug,
                &path,
                Some(format!("bark/{slug}")),
                Some(format!("run_{i}")),
                Some(format!("card_{i}")),
            )
            .unwrap();
            record_status_at(&board_dir, &slug, WorktreeStatus::GatePassed).unwrap();
        }));
    }

    for h in handles {
        h.join().unwrap();
    }

    let status = load_status_at(&board_dir);
    assert_eq!(status.len(), workers, "no concurrent lifecycle updates may be lost");
    for i in 0..workers {
        let entry = status.get(&format!("worker-{i}")).expect("missing worker status");
        assert_eq!(entry.status, WorktreeStatus::GatePassed);
    }

    std::fs::remove_dir_all(&root).ok();
}

// ============================================================================
// 2. Event-Sourced SQLite WAL, Contention, State Transitions & Replay
// ============================================================================

#[test]
fn sqlite_store_enables_wal_and_busy_timeout_and_survives_multi_connection_contention() {
    let dir = std::env::temp_dir().join(format!(
        "bark-sqlite-contention-{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("events.sqlite");

    // Initialize store and verify WAL + busy_timeout pragmas.
    let init_store = SqliteEventStore::open(&db_path).unwrap();
    assert_eq!(init_store.journal_mode().unwrap().to_lowercase(), "wal");
    assert!(
        init_store.busy_timeout_ms().unwrap() >= DEFAULT_BUSY_TIMEOUT_MS as i64,
        "busy_timeout must be >= DEFAULT_BUSY_TIMEOUT_MS"
    );

    let writers = 6usize;
    let cards_per_writer = 8usize;
    let stop_readers = Arc::new(AtomicBool::new(false));
    let reader_reads = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(Barrier::new(writers + 2));

    // 2 concurrent read-only connections simulating server readers.
    let mut reader_handles = Vec::new();
    for _ in 0..2 {
        let db = db_path.clone();
        let stop = stop_readers.clone();
        let reads = reader_reads.clone();
        let barrier = barrier.clone();
        reader_handles.push(thread::spawn(move || {
            let reader = SqliteEventStore::open_read_only(&db).unwrap();
            barrier.wait();
            while !stop.load(Ordering::Relaxed) {
                let _ = reader.global_seq().expect("reader global_seq must not hit SQLITE_BUSY");
                let _ = reader.read_all(0, 200).expect("reader read_all must not hit SQLITE_BUSY");
                reads.fetch_add(1, Ordering::Relaxed);
                thread::yield_now();
            }
        }));
    }

    // 6 concurrent writer threads, each with its OWN SqliteEventStore connection.
    let mut writer_handles = Vec::new();
    for w in 0..writers {
        let db = db_path.clone();
        let barrier = barrier.clone();
        writer_handles.push(thread::spawn(move || {
            let store = Arc::new(SqliteEventStore::open(&db).unwrap());
            let create: Dispatcher<SqliteEventStore, CreateCardCommand, BarkOrchestrator> =
                Dispatcher::from_shared(store.clone(), BarkOrchestrator);
            let start: Dispatcher<SqliteEventStore, StartCardRunCommand, BarkOrchestrator> =
                Dispatcher::from_shared(store.clone(), BarkOrchestrator);
            let started: Dispatcher<SqliteEventStore, MarkRunStartedCommand, BarkOrchestrator> =
                Dispatcher::from_shared(store.clone(), BarkOrchestrator);
            let step: Dispatcher<SqliteEventStore, TransitionStepCommand, BarkOrchestrator> =
                Dispatcher::from_shared(store.clone(), BarkOrchestrator);
            let complete: Dispatcher<SqliteEventStore, CompleteCardRunCommand, BarkOrchestrator> =
                Dispatcher::from_shared(store.clone(), BarkOrchestrator);

            barrier.wait();
            for i in 0..cards_per_writer {
                let card_id = format!("w{w}-c{i}");
                let run_id = format!("run-{w}-{i}");

                let r1 = create
                    .handle(
                        CommandId::new(),
                        &CreateCardCommand::new(&card_id, format!("Card {w}-{i}"), "todo", at(1)),
                    )
                    .expect("create_card must not hit SQLITE_BUSY");
                assert_eq!(r1.status, ReceiptStatus::Accepted);

                let r2 = start
                    .handle(
                        CommandId::new(),
                        &StartCardRunCommand::new(&card_id, &run_id, "opencode", at(2)),
                    )
                    .expect("start_card_run must not hit SQLITE_BUSY");
                assert_eq!(r2.status, ReceiptStatus::Accepted);

                started
                    .handle(
                        CommandId::new(),
                        &MarkRunStartedCommand::new(&card_id, &run_id, at(3)),
                    )
                    .expect("mark_run_started must not hit SQLITE_BUSY");

                step.handle(
                    CommandId::new(),
                    &TransitionStepCommand::new(&card_id, &run_id, "build", StepPhase::Running, at(4)),
                )
                .unwrap();
                step.handle(
                    CommandId::new(),
                    &TransitionStepCommand::new(&card_id, &run_id, "build", StepPhase::Passed, at(5)),
                )
                .unwrap();

                complete
                    .handle(
                        CommandId::new(),
                        &CompleteCardRunCommand::new(&card_id, &run_id, true, at(6)),
                    )
                    .expect("complete_card_run must not hit SQLITE_BUSY");

                start.mark_completed(&r2.command_id, at(7)).unwrap();
            }
        }));
    }

    for h in writer_handles {
        h.join().expect("writer thread panicked");
    }
    stop_readers.store(true, Ordering::Relaxed);
    for h in reader_handles {
        h.join().expect("reader thread panicked");
    }
    assert!(reader_reads.load(Ordering::Relaxed) > 0);

    // Reopen fresh handle and verify full integrity, receipt chain, and replay.
    let reopened = SqliteEventStore::open(&db_path).unwrap();
    let expected_events = (writers * cards_per_writer * 6) as u64;
    assert_eq!(reopened.global_seq().unwrap(), expected_events);
    reopened
        .verify_receipt_chain()
        .expect("SHA-256 receipt chain must remain unbroken under contention");

    let all_events = reopened.read_all(0, 10_000).unwrap();
    assert_eq!(all_events.len() as u64, expected_events);
    for (idx, ev) in all_events.iter().enumerate() {
        assert_eq!(ev.global_seq, (idx + 1) as u64);
    }

    // Incremental vs full replay parity across all projections.
    let mut inc_cards = CardProjection::default();
    let mut inc_runs = RunProjection::default();
    let mut inc_stats = BoardStatsProjection::default();
    for ev in &all_events {
        ProjectionRunner::<SqliteEventStore>::apply(&mut inc_cards, ev);
        ProjectionRunner::<SqliteEventStore>::apply(&mut inc_runs, ev);
        ProjectionRunner::<SqliteEventStore>::apply(&mut inc_stats, ev);
    }

    let runner = ProjectionRunner::new(&reopened).with_batch_size(17);
    let mut rep_cards = CardProjection::default();
    let mut rep_runs = RunProjection::default();
    let mut rep_stats = BoardStatsProjection::default();
    assert_eq!(runner.rebuild(&mut rep_cards, 0).unwrap(), expected_events);
    assert_eq!(runner.rebuild(&mut rep_runs, 0).unwrap(), expected_events);
    assert_eq!(runner.rebuild(&mut rep_stats, 0).unwrap(), expected_events);

    assert_eq!(inc_cards.cards, rep_cards.cards);
    assert_eq!(inc_runs, rep_runs);
    assert_eq!(inc_stats, rep_stats);
    assert_eq!(rep_runs.runs.len(), writers * cards_per_writer);
    for run in rep_runs.runs.values() {
        assert_eq!(run.phase, RunPhase::Passed);
        assert_eq!(run.steps.get("build"), Some(&StepPhase::Passed));
    }

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn state_transition_invariants_prevent_duplicate_terminal_and_out_of_order_writes() {
    let store = Arc::new(SqliteEventStore::in_memory().unwrap());
    let create: Dispatcher<SqliteEventStore, CreateCardCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let start: Dispatcher<SqliteEventStore, StartCardRunCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let started: Dispatcher<SqliteEventStore, MarkRunStartedCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let step: Dispatcher<SqliteEventStore, TransitionStepCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let complete: Dispatcher<SqliteEventStore, CompleteCardRunCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let gate: Dispatcher<SqliteEventStore, RecordGateCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let fail: Dispatcher<SqliteEventStore, FailCardRunCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let cancel: Dispatcher<SqliteEventStore, CancelCardRunCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);
    let interrupt: Dispatcher<SqliteEventStore, InterruptCardRunCommand, BarkOrchestrator> =
        Dispatcher::from_shared(store.clone(), BarkOrchestrator);

    create
        .handle(CommandId::new(), &CreateCardCommand::new("c1", "Invariants", "todo", at(1)))
        .unwrap();

    // Run 1: Accepted -> Running -> Step(Running -> Passed) -> GatePending -> Passed.
    let start_receipt = start
        .handle(CommandId::new(), &StartCardRunCommand::new("c1", "r1", "claude", at(2)))
        .unwrap();
    assert_eq!(start_receipt.status, ReceiptStatus::Accepted);

    assert_eq!(
        started
            .handle(CommandId::new(), &MarkRunStartedCommand::new("c1", "r1", at(3)))
            .unwrap()
            .status,
        ReceiptStatus::Accepted
    );

    // Invalid step jump: Pending -> Passed directly must be rejected.
    let bad_step = step
        .handle(
            CommandId::new(),
            &TransitionStepCommand::new("c1", "r1", "test", StepPhase::Passed, at(4)),
        )
        .unwrap();
    assert_eq!(bad_step.status, ReceiptStatus::Rejected);

    // Valid step lifecycle: Pending -> Running -> Passed.
    assert_eq!(
        step.handle(
            CommandId::new(),
            &TransitionStepCommand::new("c1", "r1", "test", StepPhase::Running, at(5)),
        )
        .unwrap()
        .status,
        ReceiptStatus::Accepted
    );
    assert_eq!(
        step.handle(
            CommandId::new(),
            &TransitionStepCommand::new("c1", "r1", "test", StepPhase::Passed, at(6)),
        )
        .unwrap()
        .status,
        ReceiptStatus::Accepted
    );

    // Duplicate terminal step transition (Passed -> Failed) must be rejected.
    assert_eq!(
        step.handle(
            CommandId::new(),
            &TransitionStepCommand::new("c1", "r1", "test", StepPhase::Failed, at(7)),
        )
        .unwrap()
        .status,
        ReceiptStatus::Rejected
    );

    // Move run to GatePending, then Passed.
    assert_eq!(
        complete
            .handle(CommandId::new(), &CompleteCardRunCommand::new("c1", "r1", false, at(8)))
            .unwrap()
            .status,
        ReceiptStatus::Accepted
    );
    assert_eq!(
        gate.handle(CommandId::new(), &RecordGateCommand::new("c1", "r1", true, at(9)))
            .unwrap()
            .status,
        ReceiptStatus::Accepted
    );

    // Duplicate / conflicting terminal transitions after Passed must ALL be rejected.
    assert_eq!(
        fail.handle(CommandId::new(), &FailCardRunCommand::new("c1", "r1", "late crash", at(10)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    assert_eq!(
        cancel
            .handle(CommandId::new(), &CancelCardRunCommand::new("c1", "r1", None, at(11)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    assert_eq!(
        interrupt
            .handle(CommandId::new(), &InterruptCardRunCommand::new("c1", "r1", at(12)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    assert_eq!(
        complete
            .handle(CommandId::new(), &CompleteCardRunCommand::new("c1", "r1", true, at(13)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    assert_eq!(
        gate.handle(CommandId::new(), &RecordGateCommand::new("c1", "r1", false, at(14)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    // Step transition on a terminal run must be rejected.
    assert_eq!(
        step.handle(
            CommandId::new(),
            &TransitionStepCommand::new("c1", "r1", "deploy", StepPhase::Running, at(15)),
        )
        .unwrap()
        .status,
        ReceiptStatus::Rejected
    );

    // Run 2 on the same card: Accepted -> Cancelled, then late Start/Gate rejected.
    assert_eq!(
        start
            .handle(CommandId::new(), &StartCardRunCommand::new("c1", "r2", "codex", at(16)))
            .unwrap()
            .status,
        ReceiptStatus::Accepted
    );
    assert_eq!(
        cancel
            .handle(
                CommandId::new(),
                &CancelCardRunCommand::new("c1", "r2", Some("user cancelled".into()), at(17)),
            )
            .unwrap()
            .status,
        ReceiptStatus::Accepted
    );
    assert_eq!(
        started
            .handle(CommandId::new(), &MarkRunStartedCommand::new("c1", "r2", at(18)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );
    assert_eq!(
        gate.handle(CommandId::new(), &RecordGateCommand::new("c1", "r2", true, at(19)))
            .unwrap()
            .status,
        ReceiptStatus::Rejected
    );

    // Verify receipt completion does not deadlock on already-completed, rejected, or missing ids.
    store.mark_receipt_completed(&start_receipt.command_id, at(20)).unwrap();
    store.mark_receipt_completed(&start_receipt.command_id, at(21)).unwrap(); // idempotent
    let missing_err = store.mark_receipt_completed(&CommandId::new(), at(22)).unwrap_err();
    assert!(matches!(missing_err, EventSourcedError::ReceiptNotFound(_)));
    let rejected_err = store.mark_receipt_completed(&bad_step.command_id, at(23)).unwrap_err();
    assert!(matches!(rejected_err, EventSourcedError::Validation(_)));

    // Verify per-run folding and projection replay.
    let stream = store.read_stream("card:c1", 0).unwrap();
    assert_eq!(run_phase_from_events(&stream, "r1"), RunPhase::Passed);
    assert!(merge_authorized(run_phase_from_events(&stream, "r1")));
    assert_eq!(step_phase_from_events(&stream, "r1", "test"), StepPhase::Passed);
    assert_eq!(run_phase_from_events(&stream, "r2"), RunPhase::Cancelled);
    assert!(!merge_authorized(run_phase_from_events(&stream, "r2")));

    let mut run_proj = RunProjection::default();
    let mut card_proj = CardProjection::default();
    let runner = ProjectionRunner::new(&*store);
    runner.rebuild(&mut run_proj, 0).unwrap();
    runner.rebuild(&mut card_proj, 0).unwrap();

    assert_eq!(run_proj.runs["r1"].phase, RunPhase::Passed);
    assert_eq!(run_proj.runs["r2"].phase, RunPhase::Cancelled);
    assert_eq!(card_proj.cards["c1"].run, Some(RunPhase::Cancelled));
}

#[test]
fn replay_ignores_out_of_order_and_duplicate_terminal_events_deterministically() {
    let store = SqliteEventStore::in_memory().unwrap();
    // Simulate a log containing out-of-order / duplicate terminal raw events.
    let raw_events = vec![
        NewEvent::new(
            "card_created",
            serde_json::json!({ "card_id": "c1", "title": "Replay", "column": "todo" }),
            at(1),
        ),
        NewEvent::new(
            "run_accepted",
            serde_json::json!({ "card_id": "c1", "run_id": "r1", "provider": "opencode" }),
            at(2),
        ),
        NewEvent::new(
            "run_started",
            serde_json::json!({ "card_id": "c1", "run_id": "r1" }),
            at(3),
        ),
        NewEvent::new(
            "run_cancelled",
            serde_json::json!({ "card_id": "c1", "run_id": "r1", "reason": "stopped" }),
            at(4),
        ),
        // Out-of-order / duplicate terminal events appended afterwards:
        NewEvent::new(
            "run_completed",
            serde_json::json!({ "card_id": "c1", "run_id": "r1", "gate_passed": true }),
            at(5),
        ),
        NewEvent::new(
            "gate_checked",
            serde_json::json!({ "card_id": "c1", "run_id": "r1", "passed": true }),
            at(6),
        ),
        NewEvent::new(
            "run_started",
            serde_json::json!({ "card_id": "c1", "run_id": "r1" }),
            at(7),
        ),
    ];
    store.append("card:c1", Some(0), &raw_events).unwrap();

    let stored = store.read_stream("card:c1", 0).unwrap();
    assert_eq!(phase_from_events(&stored), RunPhase::Cancelled);
    assert_eq!(run_phase_from_events(&stored, "r1"), RunPhase::Cancelled);
    assert!(!merge_authorized(phase_from_events(&stored)));

    let runner = ProjectionRunner::new(&store);
    let mut run_proj = RunProjection::default();
    let mut card_proj = CardProjection::default();
    runner.rebuild(&mut run_proj, 0).unwrap();
    runner.rebuild(&mut card_proj, 0).unwrap();

    assert_eq!(run_proj.runs["r1"].phase, RunPhase::Cancelled);
    assert_eq!(card_proj.cards["c1"].run, Some(RunPhase::Cancelled));
}
