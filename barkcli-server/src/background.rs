//! Background tasks: board watcher, websocket fan-out, context and run reconcilers (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

/// Auto-initialize `.board/` directory and create a default board if needed.
pub(crate) async fn auto_init() {
    let root = match barkcli_core::storage::board_dir::find_project_root() {
        Ok(dir) => dir,
        Err(_) => {
            // No project root found, try to init from CWD
            let cwd = std::env::current_dir().unwrap_or_default();
            let board_dir = cwd.join(".board");
            if !board_dir.exists() {
                if let Ok(()) = std::fs::create_dir_all(&board_dir) {
                    let config = barkcli_core::models::Config {
                        version: 1,
                        default_board: None,
                        default_columns: vec!["todo".into(), "doing".into(), "review".into(), "done".into()],
                        default_labels: vec!["bug".into(), "feature".into(), "urgent".into()],
                        priorities: vec!["low".into(), "medium".into(), "high".into()],
                        ai: None,
                        runtime: Default::default(),
                        guard: Default::default(),
                        receipts: Default::default(),
                        harness: Default::default(),
                    };
                    let config_json = serde_json::to_string_pretty(&config).unwrap_or_default();
                    let _ = std::fs::write(board_dir.join("config.json"), config_json);

                    // Create .gitignore
                    let _ = std::fs::write(
                        board_dir.join(".gitignore"),
                        "history/\nsessions/\ncontext/\nundo/\nsnapshots/\nlocks/\nmemory/\n",
                    );

                    eprintln!("barkcli: initialized .board/ directory");
                }
            }
            return;
        }
    };

    // Check if any boards exist
    let boards = list_board_files().unwrap_or_default();
    if boards.is_empty() {
        // Create a default board
        let board = Board {
            title: "My Project".into(),
            description: Some("Default board created by barkcli serve".into()),
            columns: vec![
                barkcli_core::models::Column::new("todo", "To Do"),
                barkcli_core::models::Column::new("doing", "Doing"),
                barkcli_core::models::Column::new("review", "Review"),
                barkcli_core::models::Column::new("done", "Done"),
            ],
            cards: vec![],
        };
        if let Ok(()) = board_file::write_board("my-project", &board) {
            eprintln!("barkcli: created default board 'my-project.board'");
        }
    }

    // Pin default_board when unambiguous (fresh serve / single board) so
    // CLI, MCP, and server all resolve the same board without flags.
    if let Ok(board_dir) = barkcli_core::storage::board_dir::find_board_dir() {
        if let Ok(cfg) = config_store::read_config(&board_dir) {
            if cfg.default_board.is_none() {
                if let Ok(boards) = list_board_files() {
                    if boards.len() == 1 {
                        let mut cfg = cfg;
                        cfg.default_board = Some(boards[0].clone());
                        let _ = config_store::write_config(&board_dir, &cfg);
                    }
                }
            }
        }
    }
}

// ── Project lifecycle ──

pub(crate) fn broadcast_contribution(
    tx: &broadcast::Sender<String>,
    event: &str,
    run_id: &str,
) {
    let _ = tx.send(
        serde_json::json!({
            "type": event,
            "run_id": run_id,
        })
        .to_string(),
    );
}

pub(crate) fn reconcile_runtime_runs() {
    // The thread navigator is global: reconcile runs in the open project and
    // every recent project, otherwise a cross-project run stays "running"
    // forever after a restart.
    let mut roots = vec![std::env::current_dir().unwrap_or_default()];
    roots.extend(crate::recent_projects::read_desktop_recent_project_roots());
    let mut seen = std::collections::HashSet::new();
    for root in roots {
        if !seen.insert(root.clone()) {
            continue;
        }
        let Ok(store) = barkcli_core::runtime::RuntimeStore::from_project_root(&root) else {
            continue;
        };
        for mut run in store.list_runs(None).unwrap_or_default() {
            if run.status.is_terminal() {
                continue;
            }
            // Waiting / needs-review runs are deliberately idle: no process is
            // expected. A restart must not turn a pending approval into a crash.
            if matches!(run.status.as_str(), "waiting" | "needs_review") {
                continue;
            }
            let alive = run
                .pid
                .map(barkcli_core::agent::backend::pid_alive)
                .unwrap_or(false);
            if alive {
                continue;
            }
            run.status = barkcli_core::runtime::RunStatus::Interrupted;
            run.ended_at = Some(chrono::Utc::now());
            if run.error.is_none() {
                run.error = Some("Interrupted while the server was offline".into());
            }
            let _ = store.save_run(&run);
        }
    }
}

pub(crate) async fn handle_socket(socket: WebSocket, tx: broadcast::Sender<String>) {
    let (mut sender, mut receiver) = socket.split();
    let mut rx = tx.subscribe();
    let send_task = tokio::spawn(async move {
        while let Ok(msg) = rx.recv().await {
            let version = RELOAD_VERSION.load(Ordering::SeqCst);
            // Plain `reload` strings keep the existing protocol. Structured
            // contribution events are already JSON objects and are forwarded
            // with the same version field.
            let json = if msg.trim_start().starts_with('{') {
                match serde_json::from_str::<serde_json::Value>(&msg) {
                    Ok(serde_json::Value::Object(mut object)) => {
                        object.insert("version".into(), serde_json::json!(version));
                        serde_json::Value::Object(object)
                    }
                    _ => serde_json::json!({"type": msg, "version": version}),
                }
            } else {
                serde_json::json!({"type": msg, "version": version})
            };
            if sender.send(Message::Text(json.to_string().into())).await.is_err() { break; }
        }
    });
    let recv_task = tokio::spawn(async move {
        while let Some(Ok(_)) = receiver.next().await {}
    });
    let mut send_task = send_task;
    let mut recv_task = recv_task;
    tokio::select! {
        _ = &mut send_task => {
            recv_task.abort();
        }
        _ = &mut recv_task => {
            send_task.abort();
        }
    }
}

fn is_excluded_board_dir_name(name: &str) -> bool {
    matches!(name, "worktrees" | "locks")
}

/// Defensive component-based guard ensuring events under `.board/worktrees`
/// or `.board/locks` are always ignored regardless of platform path separators.
pub(crate) fn is_under_excluded_board_dir(path: &std::path::Path) -> bool {
    let mut components = path.components().peekable();
    while let Some(comp) = components.next() {
        if let std::path::Component::Normal(name) = comp {
            if name == ".board" {
                if let Some(std::path::Component::Normal(next)) = components.peek() {
                    if next.to_str().is_some_and(is_excluded_board_dir_name) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Returns true when `path` is a metadata file (`.json`, `.jsonl`, `.yaml`)
/// inside a `.board` directory and not under an excluded subdirectory.
fn is_board_metadata_file(path: &std::path::Path) -> bool {
    if is_under_excluded_board_dir(path) {
        return false;
    }
    let has_meta_ext = matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("json") | Some("jsonl") | Some("yaml")
    );
    if !has_meta_ext {
        return false;
    }
    path.parent().is_some_and(|parent| {
        parent
            .components()
            .any(|c| matches!(c, std::path::Component::Normal(n) if n == ".board"))
    })
}

/// Register a non-recursive watch on `.board/` and recursive watches on all
/// immediate child directories except `worktrees` and `locks`. Transient
/// filesystem errors on fast-deleted directories are ignored.
fn register_board_meta_watches(
    watcher: &mut notify::RecommendedWatcher,
    board_meta_dir: &std::path::Path,
) {
    use notify::{RecursiveMode, Watcher};

    if watcher
        .watch(board_meta_dir, RecursiveMode::NonRecursive)
        .is_err()
    {
        return;
    }
    let Ok(entries) = std::fs::read_dir(board_meta_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let child = entry.path();
        if !child.is_dir() {
            continue;
        }
        if child
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(is_excluded_board_dir_name)
        {
            continue;
        }
        let _ = watcher.watch(&child, RecursiveMode::Recursive);
    }
}

pub(crate) async fn watch_board_files(tx: broadcast::Sender<String>, board_name: Option<String>) {
    let board_dir = match barkcli_core::storage::board_dir::find_project_root() {
        Ok(dir) => dir,
        Err(_) => return,
    };
    watch_board_files_at(board_dir, tx, board_name).await;
}

pub(crate) async fn watch_board_files_at(
    board_dir: std::path::PathBuf,
    tx: broadcast::Sender<String>,
    board_name: Option<String>,
) {
    use notify::event::ModifyKind;
    use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

    let board_dir = std::fs::canonicalize(&board_dir).unwrap_or(board_dir);
    let (watch_tx, mut watch_rx) =
        tokio::sync::mpsc::unbounded_channel::<Result<Event, notify::Error>>();
    let mut watcher: RecommendedWatcher = match RecommendedWatcher::new(
        move |res| {
            let _ = watch_tx.send(res);
        },
        Config::default(),
    ) {
        Ok(w) => w,
        Err(_) => return,
    };
    // Watch both the project root (for .board files) and .board/ dir (for metadata)
    if let Err(e) = watcher.watch(&board_dir, RecursiveMode::NonRecursive) {
        eprintln!("Failed to watch board directory: {}", e);
        return;
    }
    let board_meta_dir = board_dir.join(".board");
    if board_meta_dir.is_dir() {
        register_board_meta_watches(&mut watcher, &board_meta_dir);
    }
    while let Some(event) = watch_rx.recv().await {
        match event {
            Ok(Event {
                kind: kind @ (EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)),
                paths,
                ..
            }) => {
                if matches!(kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))) {
                    for path in &paths {
                        if path == &board_meta_dir && path.is_dir() {
                            register_board_meta_watches(&mut watcher, &board_meta_dir);
                        } else if path.parent() == Some(board_meta_dir.as_path())
                            && path.is_dir()
                            && !path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(is_excluded_board_dir_name)
                        {
                            let _ = watcher.watch(path, RecursiveMode::Recursive);
                        }
                    }
                }

                let mut should_reload = false;
                for path in &paths {
                    if is_under_excluded_board_dir(path) {
                        continue;
                    }
                    let ext = path.extension().and_then(|e| e.to_str());
                    // Board files
                    if ext == Some("board") {
                        if let Some(ref name) = board_name {
                            let expected = format!("{}.board", name);
                            if path.file_name().and_then(|n| n.to_str()) == Some(&expected) {
                                should_reload = true;
                            }
                        } else {
                            should_reload = true;
                        }
                    }
                    // Metadata files (specs, memory, tasks, etc.)
                    if is_board_metadata_file(path) {
                        should_reload = true;
                    }
                }
                if should_reload {
                    RELOAD_VERSION.fetch_add(1, Ordering::SeqCst);
                    let _ = tx.send("reload".to_string());
                }
            }
            Err(_) => break,
            _ => {}
        }
    }
}

/// Sleep-time compute (à la Letta): poll the evidence fingerprint every few
/// seconds; when it changes, reconcile every adopted board's context file.
/// Polling (not events) keeps this deterministic across platforms — the
/// broadcast bus only feeds the browser WebSocket, and FSEvents NonRecursive
/// delivery is unreliable for external CLI writes.
pub(crate) async fn context_reconciler_loop(board_name: Option<String>) {
    use tokio::time::{sleep, Duration};

    let poll = Duration::from_secs(5);

    // Reconcile once shortly after startup: heals a file left stale by work
    // done before the server booted (only for boards that already have one).
    sleep(Duration::from_secs(15)).await;
    reconcile_context_files(&board_name).await;
    let mut last = evidence_fingerprint();

    loop {
        sleep(poll).await;
        let fp = evidence_fingerprint();
        if fp == last {
            continue;
        }
        last = fp;
        // Small grace so multi-file saves (board + sidecar + memory) land in
        // one reconciliation pass.
        sleep(Duration::from_secs(2)).await;
        last = evidence_fingerprint();
        reconcile_context_files(&board_name).await;
    }
}

/// Fingerprint of all context-relevant evidence: every *.board at the
/// project root plus every .json/.jsonl/.yaml under .board/ — excluding
/// barkcli's own state and daemon files, which digest itself writes.
pub(crate) fn evidence_fingerprint() -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut h = DefaultHasher::new();
    let Ok(root) = barkcli_core::storage::board_dir::find_project_root() else {
        return 0;
    };

    if let Ok(rd) = std::fs::read_dir(&root) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("board") {
                stamp_file(&p, &mut h);
            }
        }
    }
    walk_evidence(&root.join(".board"), 0, &mut h);

    h.finish()
}

pub(crate) fn walk_evidence(dir: &std::path::Path, depth: u8, h: &mut std::collections::hash_map::DefaultHasher) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        // Own artifacts — digest writes these; including them would make the
        // reconciler chase its own tail. Exclude worktrees and locks to prevent
        // traversing build artifacts and ephemeral files.
        if name == "worktrees" || name == "locks" || name.starts_with("context-file.") || name.starts_with("server.") {
            continue;
        }
        if p.is_dir() {
            walk_evidence(&p, depth + 1, h);
        } else if matches!(
            p.extension().and_then(|x| x.to_str()),
            Some("json") | Some("jsonl") | Some("yaml")
        ) {
            stamp_file(&p, h);
        }
    }
}

pub(crate) fn stamp_file(path: &std::path::Path, h: &mut std::collections::hash_map::DefaultHasher) {
    use std::hash::Hash;
    if let Ok(meta) = std::fs::metadata(path) {
        if let Ok(mtime) = meta.modified() {
            if let Ok(d) = mtime.duration_since(std::time::UNIX_EPOCH) {
                d.as_nanos().hash(h);
            }
        }
        meta.len().hash(h);
        path.to_string_lossy().hash(h);
    }
}

/// Refresh context files for the boards this server is serving. `if_exists`
/// means boards that never opted into the context file are left alone.
pub(crate) async fn reconcile_context_files(board_name: &Option<String>) {
    let boards: Vec<String> = match board_name {
        Some(name) => vec![name.clone()],
        None => barkcli_core::storage::board_file::list_board_files().unwrap_or_default(),
    };
    for name in boards {
        let opts = barkcli_core::context_file::DigestOpts {
            quiet: true,
            if_exists: true,
            ..Default::default()
        };
        if let Err(e) = barkcli_core::context_file::digest::run_digest_core(&name, &opts) {
            eprintln!("barkcli context digest (reconciler): {}", e);
        }
    }
}

/// One scheduler pass over `board_dir` (what `barkcli serve` runs every
/// 30 s): only schedules `allow` accepts (trusted ones) run.
pub(crate) fn scheduler_tick(
    board_dir: &std::path::Path,
    allow: impl Fn(&barkcli_core::commands::schedule::ScheduleEntry) -> bool,
    runner: impl FnMut(&barkcli_core::commands::schedule::ScheduleEntry) -> anyhow::Result<bool>,
) -> anyhow::Result<usize> {
    barkcli_core::commands::schedule::run_due_filtered_at(board_dir, chrono::Utc::now(), allow, runner)
}

/// Warm the in-memory review queue cache at startup and refresh dirty projects
/// on a debounced schedule whenever `state.tx` broadcasts a reload or a
/// mutating route invalidates the cache.
pub(crate) async fn review_queue_refresher_loop(state: Arc<AppState>) {
    review_queue_refresher_loop_with_debounce(state, Duration::from_millis(150)).await;
}

pub(crate) async fn review_queue_refresher_loop_with_debounce(
    state: Arc<AppState>,
    debounce: Duration,
) {
    let mut rx = state.tx.subscribe();
    let notify = state.review_queue_cache.refresh_notify();

    // Warm the cache shortly after startup on Tokio's blocking pool.
    state.review_queue_cache.refresh_known_projects().await;

    loop {
        let should_refresh = tokio::select! {
            msg = rx.recv() => match msg {
                Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => true,
                Err(broadcast::error::RecvError::Closed) => break,
            },
            _ = notify.notified() => true,
        };

        if !should_refresh {
            continue;
        }

        // Debounce bursty reload / mutation notifications into a single pass.
        let deadline = tokio::time::Instant::now() + debounce;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                msg = rx.recv() => match msg {
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                _ = notify.notified() => {}
            }
        }

        state.review_queue_cache.refresh_known_projects().await;
    }
}

/// Run due schedules while the server is up, so automations need no separate
/// `barkcli schedule run` loop.
pub(crate) fn spawn_scheduler() {
    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(30));
        loop {
            tick.tick().await;
            let _ = tokio::task::spawn_blocking(|| {
                let root = barkcli_core::storage::board_dir::find_project_root()?;
                let board_dir = barkcli_core::storage::board_dir::find_board_dir()?;
                let exe = barkcli_core::commands::schedule::barkcli_exe();
                let trust = barkcli_core::commands::schedule::trust_file();
                let allow = |entry: &barkcli_core::commands::schedule::ScheduleEntry| {
                    let ok = trust.as_deref().is_some_and(|t| barkcli_core::commands::schedule::is_trusted_at(t, &root, entry));
                    if !ok {
                        static WARNED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
                        let first = WARNED.get_or_init(Default::default).lock().map(|mut w| w.insert(entry.id.clone())).unwrap_or(false);
                        if first {
                            eprintln!(
                                "schedule {} was not created on this machine; run `barkcli schedule trust {}` to let barkcli serve run it",
                                entry.id, entry.id
                            );
                        }
                    }
                    ok
                };
                scheduler_tick(&board_dir, allow, |entry| {
                    let status = std::process::Command::new(&exe)
                        .args(["run", &entry.intent, "--yes", "--backend", &entry.backend, "-b", &entry.board])
                        .current_dir(&root)
                        .status()?;
                    Ok(status.success())
                })
            })
            .await;
        }
    });
}

