use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        Path, Query, Request, State,
    },
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{
        sse::{Event, KeepAlive, Sse},
        IntoResponse, Json, Response,
    },
    routing::{delete, get, patch, post, put},
    Router,
};
use chrono::{DateTime, Local, Utc};
use futures::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, Mutex};
use tower_http::services::ServeDir;

use barkcli_core::agent::{
    AgentIdentity, AgentRegistry, AgentRole, TaskQueue, TaskRequest, TaskStatus,
};
use barkcli_core::code::SymbolIndex;
use barkcli_core::commands::hooks;
use barkcli_core::memory::store::{MemoryEntry, MemoryStore, MemoryTier, ProjectFact};
use barkcli_core::models::card::Comment;
use barkcli_core::models::spec::{Requirement, RequirementStatus, Spec, SpecStatus};
use barkcli_core::models::{Board, Sprint};
use barkcli_core::storage::board_file;
use barkcli_core::storage::board_file::{list_board_files, read_board};
use barkcli_core::storage::config_store;
use barkcli_core::storage::context::read_context;
use barkcli_core::storage::sessions;
use barkcli_core::storage::{milestones, sprints};

mod auth;
mod error;
mod background;
mod recent_projects;
mod review_queue_cache;
mod routes;
mod state;
#[allow(unused_imports)]
use routes::{agents::*, boards::*, bundles::*, chat::*, checkpoints::*, git::*, memory::*, models::*, orchestration::*, project::*, review::*, runs::*, specs::*, tasks::*, threads::*, usage::*, voice::*};
use state::*;
#[allow(unused_imports)]
use review_queue_cache::*;
#[allow(unused_imports)]
use recent_projects::*;
#[allow(unused_imports)]
use background::*;
#[allow(unused_imports)]
use error::*;
#[allow(unused_imports)]
use auth::*;

#[allow(dead_code)]
static INDEX_HTML_FALLBACK: &str = include_str!("./index.html");

static RELOAD_VERSION: AtomicU64 = AtomicU64::new(1);
/// The port this server is listening on (0 until bound); dev-server
/// detection never offers Bark's own port.
pub(crate) static SERVER_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

pub async fn run(
    port: u16,
    board_name: Option<&str>,
    open_browser: bool,
    host: &str,
    token: Option<String>,
) -> Result<()> {
    run_with_shutdown(
        port,
        board_name,
        open_browser,
        host,
        token,
        default_shutdown_signal(),
    )
    .await
}

async fn default_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

/// Same as [`run`], but stops accepting connections when `shutdown` resolves.
/// The desktop app uses this to guarantee the server dies with the window.
pub async fn run_with_shutdown<F>(
    port: u16,
    board_name: Option<&str>,
    open_browser: bool,
    host: &str,
    token: Option<String>,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    // Every bind requires a token: an explicit `--token`, else a fresh
    // random one (loopback is not a security boundary against other local
    // processes or browser CSRF). It is persisted 0600 and never printed.
    let token = Some(effective_token(host, token));

    // Auto-init: create .board/ if it doesn't exist
    auto_init().await;
    register_recent_project_root(&project_root_or_cwd());
    reconcile_runtime_runs();
    spawn_scheduler();

    // Background auto-sync of AI models if enabled
    tokio::spawn(async {
        let settings = barkcli_core::settings::load();
        if settings.models.auto_sync {
            let _ = tokio::task::spawn_blocking(barkcli_core::runtime::provider::sync_all_models).await;
        }
    });

    let (tx, _) = broadcast::channel::<String>(16);
    let (thread_tx, _) = broadcast::channel::<barkcli_core::threads::ThreadEvent>(128);

    let state = Arc::new(AppState {
        board_name: board_name.map(|s| s.to_string()),
        host: host.to_string(),
        token,
        tx: tx.clone(),
        thread_tx: thread_tx.clone(),
        code_cache: Arc::new(CodeCacheState::new()),
        review_queue_cache: Arc::new(ReviewQueueCache::new()),
        chat: Arc::new(StdMutex::new(HashMap::new())),
        voice_recording: Arc::new(StdMutex::new(None)),
        started_at: Instant::now(),
    });

    let app = build_router(state.clone());

    let watch_tx = tx.clone();
    let watch_board_name = board_name.map(|s| s.to_string());
    let watch_handle = tokio::spawn(async move {
        watch_board_files(watch_tx, watch_board_name).await;
    });

    // Sleep-time reconciler: fingerprint the evidence files every few
    // seconds; when anything changed, regenerate each adopted board's
    // project_context.md so the file is always trustworthy at the next
    // session start. Digest is content-idempotent — no-op runs write nothing
    // and produce no watcher echo.
    let recon_board = board_name.map(|s| s.to_string());
    tokio::spawn(async move {
        context_reconciler_loop(recon_board).await;
    });

    // Warm the in-memory review queue cache at startup and refresh dirty
    // projects asynchronously after reload broadcasts or local mutations.
    let review_cache_state = state.clone();
    tokio::spawn(async move {
        review_queue_refresher_loop(review_cache_state).await;
    });

    if !is_loopback_host(host) {
        eprintln!(
            "warning: binding to {} — the board is reachable from your network; \
             every API call requires the session token.",
            host
        );
    }
    if let Some(t) = &state.token {
        // Never print the secret: it would land in terminal scrollback, logs,
        // and CI output. Persist it 0600 beside the board metadata instead;
        // browsers exchange it once via `/?token=…` for an HttpOnly cookie.
        let token_path = write_session_token(t, port);
        match &token_path {
            Ok(path) => eprintln!(
                "note: API access requires a session token (stored in {}, mode 0600; open /?token=… once in a browser or send Authorization: Bearer)",
                path.display()
            ),
            Err(_) => eprintln!(
                "note: API access requires a session token (use --token to supply one; open /?token=… once in a browser or send Authorization: Bearer)"
            ),
        }
    }

    let addr = format!("{}:{}", host, port);
    // Bind first so port 0 (desktop / tests) reports the real port, and a
    // failed bind never announces a URL that is not listening.
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .context(format!("failed to bind to {}", addr))?;
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    SERVER_PORT.store(port, std::sync::atomic::Ordering::Relaxed);
    println!("Board server listening on http://localhost:{}", port);
    if !is_loopback_host(host) {
        let shown = if matches!(host, "0.0.0.0" | "::" | "[::]") { "<this-machine-ip>" } else { host };
        println!(
            "From another device: http://{}:{} (send Authorization: Bearer with the token from the session-token file)",
            shown, port
        );
    }

    if open_browser {
        let url = match &state.token {
            Some(t) => format!("http://localhost:{}/?token={}", port, t),
            None => format!("http://localhost:{}", port),
        };
        if let Err(e) = open::that(url) {
            eprintln!("Failed to open browser: {}", e);
        }
    }

    let serve_result = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await;

    watch_handle.abort();
    if let Some(token) = state.token.as_deref() {
        remove_session_token(token);
    }

    serve_result.context("server error")?;

    Ok(())
}

/// Assemble the production Axum router with explicit per-route [`AuthScope`]
/// annotations on every registered endpoint and method.
pub(crate) fn build_router(state: Arc<AppState>) -> Router {
    let s = state.clone();
    Router::new()
        .route("/api/project", scoped(AuthScope::Read, &s, get(project_handler)))
        .route("/api/projects", scoped(AuthScope::Read, &s, get(projects_handler)))
        .route(
            "/api/settings",
            scoped(AuthScope::Read, &s, get(get_settings_handler))
                .merge(scoped(AuthScope::Exec, &s, put(save_settings_handler))),
        )
        .route("/api/ollama/probe", scoped(AuthScope::Operate, &s, post(ollama_probe_handler)))
        .route("/api/project/onboard", scoped(AuthScope::Exec, &s, post(onboard_project_handler)))
        .route("/api/project/init-git", scoped(AuthScope::Exec, &s, post(init_git_handler)))
        .route("/api/hooks", scoped(AuthScope::Read, &s, get(hooks_status_handler)))
        .route("/api/hooks/install", scoped(AuthScope::Exec, &s, post(install_hooks_handler)))
        .route("/api/boards", scoped(AuthScope::Read, &s, get(list_boards_handler)))
        .route(
            "/api/board",
            scoped(AuthScope::Read, &s, get(get_board_handler))
                .merge(scoped(AuthScope::Maintain, &s, put(save_board_handler))),
        )
        .route(
            "/api/threads",
            scoped(AuthScope::Read, &s, get(list_threads_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_thread_handler))),
        )
        .route(
            "/api/threads/{id}",
            scoped(AuthScope::Read, &s, get(get_thread_handler))
                .merge(scoped(AuthScope::Maintain, &s, patch(update_thread_handler)))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_thread_handler))),
        )
        .route("/api/threads/{id}/fork", scoped(AuthScope::Operate, &s, post(fork_thread_handler)))
        .route("/api/threads/{id}/messages", scoped(AuthScope::Operate, &s, post(post_thread_message_handler)))
        .route("/api/threads/{id}/chat", scoped(AuthScope::Operate, &s, post(chat_thread_handler)))
        .route("/api/threads/{id}/chat/stop", scoped(AuthScope::Operate, &s, post(stop_chat_handler)))
        .route("/api/threads/{id}/answer", scoped(AuthScope::Exec, &s, post(answer_thread_question_handler)))
        .route("/api/threads/{id}/stream", scoped(AuthScope::Read, &s, get(stream_thread_handler)))
        .route(
            "/api/threads/{id}/runs",
            scoped(AuthScope::Read, &s, get(list_thread_runs_handler))
                .merge(scoped(AuthScope::Operate, &s, post(start_thread_run_handler))),
        )
        .route("/api/providers", scoped(AuthScope::Read, &s, get(list_providers_handler)))
        .route("/api/providers/{id}/probe", scoped(AuthScope::Operate, &s, post(probe_provider_handler)))
        .route("/api/providers/{id}/models", scoped(AuthScope::Read, &s, get(provider_models_handler)))
        .route("/api/models/sync-status", scoped(AuthScope::Read, &s, get(model_sync_status_handler)))
        .route("/api/models/sync", scoped(AuthScope::Operate, &s, post(model_sync_handler)))
        .route("/api/models/custom", scoped(AuthScope::Exec, &s, post(model_custom_handler)))
        .route("/api/models/settings", scoped(AuthScope::Exec, &s, put(model_settings_handler)))
        .route("/api/runs/{id}", scoped(AuthScope::Read, &s, get(get_run_handler)))
        .route("/api/runs/{id}/ancestry", scoped(AuthScope::Read, &s, get(run_ancestry_handler)))
        .route("/api/runs/{id}/link", scoped(AuthScope::Maintain, &s, post(link_run_handler)))
        .route("/api/runs/{id}/verify", scoped(AuthScope::Maintain, &s, post(verify_run_handler)))
        .route(
            "/api/contributions",
            scoped(AuthScope::Read, &s, get(contributions_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_contribution_handler))),
        )
        .route("/api/contributions/analyze", scoped(AuthScope::Read, &s, get(contributions_handler)))
        .route("/api/contributions/duplicates", scoped(AuthScope::Read, &s, get(contribution_duplicates_handler)))
        .route("/api/runs/{id}/diff", scoped(AuthScope::Read, &s, get(run_diff_handler)))
        .route(
            "/api/runs/{id}/gate",
            scoped(AuthScope::Read, &s, get(run_gate_handler))
                .merge(scoped(AuthScope::Exec, &s, post(check_run_handler))),
        )
        .route("/api/runs/{id}/context", scoped(AuthScope::Read, &s, get(run_context_handler)))
        .route("/api/runs/{id}/stop", scoped(AuthScope::Operate, &s, post(stop_run_handler)))
        .route("/api/runs/{id}/steer", scoped(AuthScope::Operate, &s, post(steer_run_handler)))
        .route("/api/runs/{id}/merge", scoped(AuthScope::Maintain, &s, post(merge_run_handler)))
        .route("/api/context/preview", scoped(AuthScope::Operate, &s, post(context_preview_handler)))
        .route("/api/sessions/{id}/transcript", scoped(AuthScope::Read, &s, get(session_transcript_handler)))
        .route("/api/sessions/{id}/stop", scoped(AuthScope::Operate, &s, post(session_stop_handler)))
        .route("/api/sessions/{id}/steer", scoped(AuthScope::Operate, &s, post(session_steer_handler)))
        .route("/api/sessions/{id}/fork", scoped(AuthScope::Operate, &s, post(session_fork_handler)))
        .route("/api/sessions/{id}/eval", scoped(AuthScope::Read, &s, get(session_eval_handler)))
        .route("/api/tasks/{id}/race", scoped(AuthScope::Operate, &s, post(task_race_handler)))
        .route("/api/tasks/{id}/diff", scoped(AuthScope::Read, &s, get(task_diff_handler)))
        .route(
            "/api/sprints",
            scoped(AuthScope::Read, &s, get(sprints_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(start_sprint_handler))),
        )
        .route("/api/sprints/end", scoped(AuthScope::Maintain, &s, post(end_sprint_handler)))
        .route(
            "/api/milestones",
            scoped(AuthScope::Read, &s, get(milestones_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_milestone_handler))),
        )
        .route(
            "/api/milestones/{id}",
            scoped(AuthScope::Maintain, &s, patch(update_milestone_handler))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_milestone_handler))),
        )
        .route("/api/milestones/{id}/assign", scoped(AuthScope::Maintain, &s, post(assign_milestone_card_handler)))
        .route("/api/milestones/{id}/ship", scoped(AuthScope::Maintain, &s, post(ship_milestone_handler)))
        .route("/api/roadmap", scoped(AuthScope::Read, &s, get(roadmap_handler)))
        .route(
            "/api/merge-trains",
            scoped(AuthScope::Read, &s, get(list_trains_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(plan_train_handler))),
        )
        .route("/api/merge-trains/{id}", scoped(AuthScope::Read, &s, get(get_train_handler)))
        .route("/api/merge-trains/{id}/run", scoped(AuthScope::Maintain, &s, post(run_train_handler)))
        .route("/api/gate/check", scoped(AuthScope::Exec, &s, post(gate_check_handler)))
        .route("/api/worktrees", scoped(AuthScope::Read, &s, get(worktrees_handler)))
        .route("/api/worktrees/inventory", scoped(AuthScope::Read, &s, get(worktree_inventory_handler)))
        .route("/api/worktrees/cleanup", scoped(AuthScope::Maintain, &s, post(worktree_cleanup_handler)))
        .route("/api/worktrees/{slug}/checkpoint", scoped(AuthScope::Maintain, &s, post(worktree_checkpoint_handler)))
        .route("/api/health", scoped(AuthScope::Read, &s, get(health_handler)))
        .route("/api/proxy", scoped(AuthScope::Read, &s, get(browser_proxy_handler)))
        .route("/api/dev-servers", scoped(AuthScope::Read, &s, get(dev_servers_handler)))
        .route("/api/voice/status", scoped(AuthScope::Read, &s, get(voice_status_handler)))
        .route("/api/voice/start", scoped(AuthScope::Exec, &s, post(voice_start_handler)))
        .route("/api/voice/stop", scoped(AuthScope::Operate, &s, post(voice_stop_handler)))
        .route("/api/voice/cancel", scoped(AuthScope::Operate, &s, post(voice_cancel_handler)))
        .route("/api/voice/transcribe", scoped(AuthScope::Exec, &s, post(voice_transcribe_handler)))
        .route("/api/agent-loop/tools", scoped(AuthScope::Read, &s, get(agent_loop_tools_handler)))
        .route("/api/history", scoped(AuthScope::Read, &s, get(history_handler)))
        .route("/api/sessions", scoped(AuthScope::Read, &s, get(sessions_handler)))
        .route("/api/sessions/stats", scoped(AuthScope::Read, &s, get(session_stats_handler)))
        .route("/api/agenda", scoped(AuthScope::Read, &s, get(agenda_handler)))
        .route("/api/reports", scoped(AuthScope::Read, &s, get(reports_handler)))
        .route("/api/usage", scoped(AuthScope::Read, &s, get(usage_handler)))
        .route("/api/run/live", scoped(AuthScope::Read, &s, get(run_live_handler)))
        .route("/api/context", scoped(AuthScope::Read, &s, get(context_handler)))
        .route("/api/context/sync", scoped(AuthScope::Maintain, &s, post(sync_context_handler)))
        .route("/api/context/clear", scoped(AuthScope::Maintain, &s, post(clear_context_handler)))
        .route("/api/context/file", scoped(AuthScope::Read, &s, get(context_file_handler)))
        .route("/api/context/file/digest", scoped(AuthScope::Maintain, &s, post(context_file_digest_handler)))
        .route("/api/context/wire", scoped(AuthScope::Maintain, &s, post(context_wire_handler)))
        .route("/api/code", scoped(AuthScope::Read, &s, get(code_handler)))
        .route("/api/config", scoped(AuthScope::Read, &s, get(config_handler)))
        // Review, repository, editor, and ship actions (M4)
        .route("/api/reviews/{id}", scoped(AuthScope::Read, &s, get(review_state_handler)))
        .route("/api/reviews/{id}/viewed", scoped(AuthScope::Operate, &s, post(review_viewed_handler)))
        .route(
            "/api/reviews/{id}/comments",
            scoped(AuthScope::Operate, &s, post(review_add_comment_handler)),
        )
        .route(
            "/api/reviews/{id}/comments/{comment_id}",
            scoped(AuthScope::Maintain, &s, delete(review_delete_comment_handler)),
        )
        .route(
            "/api/reviews/{id}/comments/{comment_id}/resolve",
            scoped(AuthScope::Operate, &s, post(review_resolve_comment_handler)),
        )
        .route("/api/runs/{id}/request-changes", scoped(AuthScope::Maintain, &s, post(request_changes_handler)))
        .route("/api/runs/{id}/ask", scoped(AuthScope::Operate, &s, post(ask_about_run_handler)))
        // Trust layer: receipts, guard, review queue (SPEC-007)
        .route("/api/receipts", scoped(AuthScope::Read, &s, get(list_receipts_handler)))
        .route("/api/receipts/{id}", scoped(AuthScope::Read, &s, get(get_receipt_handler)))
        .route("/api/receipts/{id}/verify", scoped(AuthScope::Exec, &s, post(verify_receipt_handler)))
        .route("/api/guard/scan", scoped(AuthScope::Operate, &s, post(guard_scan_handler)))
        .route("/api/review/queue", scoped(AuthScope::Read, &s, get(review_queue_handler)))
        .route("/api/review/count", scoped(AuthScope::Read, &s, get(review_count_handler)))
        .route("/api/editor/detect", scoped(AuthScope::Read, &s, get(editor_detect_handler)))
        .route("/api/open", scoped(AuthScope::Exec, &s, post(open_file_handler)))
        .route("/api/repo/tree", scoped(AuthScope::Read, &s, get(repo_tree_handler)))
        .route("/api/repo/file", scoped(AuthScope::Read, &s, get(repo_file_handler)))
        .route("/api/exec", scoped(AuthScope::Exec, &s, post(exec_handler)))
        .route("/api/exec/stream", scoped(AuthScope::Exec, &s, post(exec_stream_handler)))
        .route(
            "/api/rules",
            scoped(AuthScope::Read, &s, get(list_rules_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(add_rule_handler))),
        )
        .route("/api/rules/{title}", scoped(AuthScope::Maintain, &s, delete(delete_rule_handler)))
        .route(
            "/api/schedules",
            scoped(AuthScope::Read, &s, get(list_schedules_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(add_schedule_handler))),
        )
        .route("/api/schedules/{id}", scoped(AuthScope::Maintain, &s, delete(delete_schedule_handler)))
        .route("/api/schedules-run-due", scoped(AuthScope::Exec, &s, post(run_schedules_handler)))
        .route("/api/git/status", scoped(AuthScope::Read, &s, get(git_status_handler)))
        .route("/api/git/diff", scoped(AuthScope::Read, &s, get(git_working_diff_handler)))
        .route("/api/git/worktrees", scoped(AuthScope::Read, &s, get(git_worktrees_handler)))
        .route("/api/git/commit", scoped(AuthScope::Exec, &s, post(git_commit_handler)))
        .route("/api/git/push", scoped(AuthScope::Exec, &s, post(git_push_handler)))
        .route("/api/git/merge", scoped(AuthScope::Exec, &s, post(git_merge_handler)))
        .route("/api/git/pr", scoped(AuthScope::Exec, &s, post(git_pr_handler)))
        .route("/api/git/pull-requests", scoped(AuthScope::Read, &s, get(git_list_prs_handler)))
        .route("/api/git/pull-requests/{number}", scoped(AuthScope::Read, &s, get(git_get_pr_handler)))
        // Liveness probe (public — see `auth_layer`); no disk access.
        .route("/api/ping", scoped(AuthScope::Public, &s, get(ping_handler)))
        .route("/api/auth/session", scoped(AuthScope::Read, &s, get(auth_session_handler)))
        // Management layer endpoints
        .route(
            "/api/tasks",
            scoped(AuthScope::Read, &s, get(list_tasks_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_task_handler))),
        )
        .route(
            "/api/tasks/{task_id}",
            scoped(AuthScope::Read, &s, get(get_task_handler))
                .merge(scoped(AuthScope::Maintain, &s, put(update_task_handler)))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_task_handler))),
        )
        .route("/api/tasks/{task_id}/claim", scoped(AuthScope::Operate, &s, post(claim_task_handler)))
        .route("/api/tasks/{task_id}/complete", scoped(AuthScope::Exec, &s, post(complete_task_handler)))
        .route("/api/tasks/{task_id}/fail", scoped(AuthScope::Operate, &s, post(fail_task_handler)))
        .route("/api/tasks/create-and-run", scoped(AuthScope::Operate, &s, post(create_and_run_task_handler)))
        .route("/api/board/cards/{card_id}/plan-and-run", scoped(AuthScope::Operate, &s, post(card_plan_and_run_handler)))
        .route(
            "/api/agents",
            scoped(AuthScope::Read, &s, get(list_agents_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(register_agent_handler))),
        )
        .route(
            "/api/agents/{agent_id}",
            scoped(AuthScope::Read, &s, get(get_agent_handler))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_agent_handler))),
        )
        .route("/api/agents/{agent_id}/status", scoped(AuthScope::Read, &s, get(agent_status_handler)))
        .route("/api/roles", scoped(AuthScope::Read, &s, get(list_roles_handler)))
        .route(
            "/api/agents/profiles",
            scoped(AuthScope::Read, &s, get(list_profiles_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(save_profile_handler))),
        )
        .route("/api/agents/profiles/default", scoped(AuthScope::Maintain, &s, post(default_team_handler)))
        .route(
            "/api/agents/profiles/{profile_id}/status",
            scoped(AuthScope::Maintain, &s, post(profile_status_handler)),
        )
        .route("/api/agents/assign", scoped(AuthScope::Maintain, &s, post(assign_agent_handler)))
        .route("/api/orchestra", scoped(AuthScope::Read, &s, get(orchestra_snapshot_handler)))
        .route("/api/orchestra/tick", scoped(AuthScope::Operate, &s, post(orchestra_tick_handler)))
        .route("/api/orchestra/plans", scoped(AuthScope::Maintain, &s, post(create_orchestra_plan_handler)))
        .route(
            "/api/orchestra/plans/{plan_id}",
            scoped(AuthScope::Read, &s, get(get_orchestra_plan_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/approve",
            scoped(AuthScope::Maintain, &s, post(approve_orchestra_plan_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/dispatch",
            scoped(AuthScope::Operate, &s, post(dispatch_orchestra_plan_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/cancel",
            scoped(AuthScope::Operate, &s, post(cancel_orchestra_plan_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/assign",
            scoped(AuthScope::Maintain, &s, post(assign_orchestra_task_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/assignments",
            scoped(AuthScope::Read, &s, get(orchestra_task_assignments_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/retry",
            scoped(AuthScope::Operate, &s, post(retry_orchestra_task_handler)),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/questions/{question_id}/answer",
            scoped(AuthScope::Operate, &s, post(answer_orchestra_question_handler)),
        )
        .route("/api/runs/{id}/approve", scoped(AuthScope::Maintain, &s, post(approve_run_handler)))
        .route("/api/runs/{id}/answer", scoped(AuthScope::Operate, &s, post(answer_run_handler)))
        .route("/api/orchestrate/next", scoped(AuthScope::Operate, &s, post(orchestrate_next_handler)))
        .route("/api/orchestrate/cycle", scoped(AuthScope::Operate, &s, post(orchestrate_cycle_handler)))
        .route("/api/orchestrate/status", scoped(AuthScope::Read, &s, get(orchestrate_status_handler)))
        // Memory endpoints
        .route(
            "/api/memory",
            scoped(AuthScope::Read, &s, get(list_memory_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(add_memory_handler))),
        )
        .route("/api/memory/{id}", scoped(AuthScope::Maintain, &s, delete(delete_memory_handler)))
        .route("/api/memory/stats", scoped(AuthScope::Read, &s, get(memory_stats_handler)))
        .route("/api/memory/fact", scoped(AuthScope::Maintain, &s, post(add_fact_handler)))
        .route("/api/memory/facts", scoped(AuthScope::Read, &s, get(list_facts_handler)))
        .route("/api/memory/ingest", scoped(AuthScope::Maintain, &s, post(ingest_memory_handler)))
        .route("/api/memory/consolidate", scoped(AuthScope::Maintain, &s, post(consolidate_memory_handler)))
        // Brain graph endpoints
        .route("/api/brain", scoped(AuthScope::Read, &s, get(brain_graph_handler)))
        .route("/api/brain/node/{id}", scoped(AuthScope::Read, &s, get(brain_node_handler)))
        // Specs endpoints
        .route(
            "/api/specs",
            scoped(AuthScope::Read, &s, get(list_specs_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_spec_handler))),
        )
        .route("/api/specs/coverage", scoped(AuthScope::Read, &s, get(specs_coverage_handler)))
        .route(
            "/api/specs/{spec_id}",
            scoped(AuthScope::Read, &s, get(get_spec_handler))
                .merge(scoped(AuthScope::Maintain, &s, put(update_spec_handler)))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_spec_handler))),
        )
        .route("/api/specs/{spec_id}/requirements", scoped(AuthScope::Maintain, &s, post(add_requirement_handler)))
        .route(
            "/api/specs/{spec_id}/requirements/{req_id}",
            scoped(AuthScope::Maintain, &s, put(update_requirement_handler)),
        )
        .route("/api/specs/{spec_id}/trace", scoped(AuthScope::Read, &s, get(trace_spec_handler)))
        .route("/api/specs/scan-stale", scoped(AuthScope::Maintain, &s, post(scan_stale_handler)))
        // Checkpoint endpoints
        .route(
            "/api/checkpoints",
            scoped(AuthScope::Read, &s, get(list_checkpoints_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(save_checkpoint_handler))),
        )
        .route("/api/checkpoints/{id}/restore", scoped(AuthScope::Maintain, &s, post(restore_checkpoint_handler)))
        // Undo/Diff/Blame endpoints
        .route("/api/undo", scoped(AuthScope::Maintain, &s, post(undo_handler)))
        .route("/api/diff", scoped(AuthScope::Read, &s, get(diff_handler)))
        .route("/api/blame/{card_id}", scoped(AuthScope::Read, &s, get(blame_handler)))
        .route("/api/snapshot", scoped(AuthScope::Maintain, &s, post(snapshot_handler)))
        // Import/Export endpoints
        .route("/api/export", scoped(AuthScope::Read, &s, get(export_handler)))
        .route("/api/import", scoped(AuthScope::Maintain, &s, post(import_handler)))
        // Validate/Doctor endpoints
        .route("/api/validate", scoped(AuthScope::Read, &s, get(validate_handler)))
        .route("/api/doctor", scoped(AuthScope::Maintain, &s, post(doctor_handler)))
        // Board CRUD
        .route("/api/boards/create", scoped(AuthScope::Maintain, &s, post(create_board_handler)))
        .route("/api/boards/{name}", scoped(AuthScope::Maintain, &s, delete(delete_board_handler)))
        // Card comments
        .route("/api/board/cards/{card_id}/comments", scoped(AuthScope::Operate, &s, post(add_comment_handler)))
        // Mind endpoints (SPEC-004 R2)
        .route("/api/mind", scoped(AuthScope::Read, &s, get(mind_snapshot_handler)))
        .route("/api/mind/digest", scoped(AuthScope::Read, &s, get(mind_digest_handler)))
        // Autopilot endpoints (agent-driven loop with human gates)
        .route("/api/autopilot/status", scoped(AuthScope::Read, &s, get(autopilot_status_handler)))
        .route("/api/intake", scoped(AuthScope::Operate, &s, post(intake_handler)))
        .route("/api/autopilot/propose", scoped(AuthScope::Operate, &s, post(autopilot_propose_handler)))
        .route("/api/autopilot/approve", scoped(AuthScope::Maintain, &s, post(autopilot_approve_handler)))
        .route("/api/autopilot/reject", scoped(AuthScope::Maintain, &s, post(autopilot_reject_handler)))
        .route("/api/review", scoped(AuthScope::Operate, &s, post(review_handler)))
        // Smart History Bundles
        .route("/api/bundles", scoped(AuthScope::Read, &s, get(list_bundles_handler)))
        .route("/api/bundles/scan", scoped(AuthScope::Operate, &s, post(scan_bundles_handler)))
        .route("/api/bundles/tree", scoped(AuthScope::Read, &s, get(bundle_tree_handler)))
        .route("/api/bundles/export", scoped(AuthScope::Read, &s, get(export_bundles_handler)))
        .route("/api/bundles/export-branch", scoped(AuthScope::Exec, &s, post(export_branch_handler)))
        .route(
            "/api/bundles/{id}",
            scoped(AuthScope::Read, &s, get(get_bundle_handler))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_bundle_handler))),
        )
        .route("/api/bundles/{id}/approve", scoped(AuthScope::Maintain, &s, post(approve_bundle_handler)))
        .route("/api/bundles/{id}/reject", scoped(AuthScope::Maintain, &s, post(reject_bundle_handler)))
        .route("/api/bundles/{id}/seal", scoped(AuthScope::Maintain, &s, post(seal_bundle_handler)))
        .route("/api/bundles/{id}/rename", scoped(AuthScope::Maintain, &s, put(rename_bundle_handler)))
        .route("/api/bundles/merge", scoped(AuthScope::Maintain, &s, post(merge_bundles_handler)))
        .route("/api/bundles/split", scoped(AuthScope::Maintain, &s, post(split_bundle_handler)))
        .route("/api/bundles/move", scoped(AuthScope::Maintain, &s, post(move_commit_handler)))
        // Git history & visualizer
        .route("/api/git/commits", scoped(AuthScope::Read, &s, get(git_commits_handler)))
        .route("/api/git/diff/{sha}", scoped(AuthScope::Read, &s, get(git_diff_handler)))
        .route("/api/git/assign", scoped(AuthScope::Exec, &s, post(git_assign_handler)))
        // Skills endpoints (SPEC-004 R2)
        .route(
            "/api/skills",
            scoped(AuthScope::Read, &s, get(list_skills_handler))
                .merge(scoped(AuthScope::Maintain, &s, post(create_skill_handler))),
        )
        .route("/api/skills/remote", scoped(AuthScope::Read, &s, get(remote_skills_handler)))
        .route("/api/skills/remote/{id}/preview", scoped(AuthScope::Read, &s, get(remote_skill_preview_handler)))
        .route("/api/skills/remote/import", scoped(AuthScope::Exec, &s, post(import_remote_skill_handler)))
        .route("/api/skills/install", scoped(AuthScope::Exec, &s, post(install_skills_handler)))
        .route("/api/skills/discover", scoped(AuthScope::Read, &s, get(discover_skills_handler)))
        .route("/api/skills/discover/import", scoped(AuthScope::Maintain, &s, post(import_discovered_skill_handler)))
        .route("/api/toolchain", scoped(AuthScope::Read, &s, get(toolchain_handler)))
        .route(
            "/api/skills/{id}",
            scoped(AuthScope::Read, &s, get(get_skill_handler))
                .merge(scoped(AuthScope::Maintain, &s, patch(update_skill_handler)))
                .merge(scoped(AuthScope::Maintain, &s, delete(delete_skill_handler))),
        )
        // Documentation endpoints
        .route("/api/docs", scoped(AuthScope::Read, &s, get(list_docs_handler)))
        .route("/api/docs/{file}", scoped(AuthScope::Read, &s, get(get_doc_handler)))
        .route("/ws", scoped(AuthScope::Read, &s, get(ws_handler)))
        .fallback_service(ServeDir::new(static_dir("web/dist")).fallback(
            // Fallback to old VS Code extension assets.
            ServeDir::new(static_dir("vscode-extension/dist")),
        ))
        .layer(middleware::from_fn_with_state(state.clone(), bootstrap_layer))
        .with_state(state)
}

/// Path of the 0600 session-token file persisted beside `.board` metadata.
pub(crate) fn session_token_path() -> Option<std::path::PathBuf> {
    barkcli_core::storage::board_dir::find_board_dir()
        .ok()
        .map(|dir| dir.join("server-token"))
}

fn write_session_token(token: &str, port: u16) -> Result<std::path::PathBuf> {
    let path = session_token_path().context("no board directory for session token")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let body = serde_json::json!({
        "token": token,
        "port": port,
        "created_at": Utc::now().to_rfc3339(),
    });
    std::fs::write(&path, serde_json::to_string_pretty(&body)?)
        .with_context(|| format!("failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

fn remove_session_token(expected: &str) {
    let Some(path) = session_token_path() else { return };
    // Multiple servers (desktop app + standalone `serve`) can share a board
    // directory; only remove the file if it still holds our token.
    let ours = std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
        .and_then(|value| value.get("token").and_then(|v| v.as_str()).map(str::to_string))
        .is_some_and(|token| token == expected);
    if ours {
        let _ = std::fs::remove_file(path);
    }
}

/// Locate a static asset directory from the executable, not just the cwd.
///
/// A double-clicked `.app` runs with cwd `/`, so the old `ServeDir::new("web/dist")`
/// silently served nothing. Walk up from the binary (and check the macOS
/// `Resources` folder) so web and desktop share the same bundle.
fn static_dir(rel: &str) -> std::path::PathBuf {
    if rel == "web/dist" {
        if let Some(dir) = std::env::var_os("BARKCLI_WEB_DIST") {
            let path = std::path::PathBuf::from(dir);
            if path.is_dir() {
                return path;
            }
        }
    }

    let cwd = std::env::current_dir().unwrap_or_default();
    let from_cwd = cwd.join(rel);
    if from_cwd.is_dir() {
        return from_cwd;
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            let Some(current) = dir else { break };
            let candidate = current.join(rel);
            if candidate.is_dir() {
                return candidate;
            }
            // macOS bundle: Contents/MacOS/barkcli → Contents/Resources/...
            let resources = current.join("..").join("Resources").join(rel);
            if resources.is_dir() {
                return resources;
            }
            dir = current.parent().map(|p| p.to_path_buf());
        }
    }

    from_cwd
}

/// Validate a board name supplied by the client. Blocks path traversal
/// (`../`, absolute paths, leading/trailing dots, null bytes) by only allowing safe identifiers.
fn sanitize_name(name: &str) -> Result<String, ServerError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(ServerError::bad("board name is empty"));
    }
    if name.len() > 64 {
        return Err(ServerError::bad("board name too long (max 64 chars)"));
    }
    if name.contains("..") || name.starts_with('.') || name.ends_with('.') || name.contains('/') || name.contains('\\') {
        return Err(ServerError::bad(format!(
            "invalid board name '{}': path traversal sequences and leading/trailing dots are not allowed",
            name
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
    {
        return Err(ServerError::bad(format!(
            "invalid board name '{}': only letters, digits, '.', '_' and '-' allowed",
            name
        )));
    }
    Ok(name.to_string())
}

#[derive(Deserialize)]
struct BoardQuery { name: Option<String> }

/// Resolve the board name: explicit query param > state default > single board.
fn resolve_board_name(state: &AppState, query: Option<String>) -> Result<String, ServerError> {
    let name = match query.or(state.board_name.clone()).unwrap_or_default() {
        n if !n.is_empty() => sanitize_name(&n)?,
        _ => {
            // Respect config default_board like the CLI (not just first file).
            let def = barkcli_core::storage::board_dir::find_board_dir()
                .ok()
                .and_then(|d| config_store::read_config(&d).ok())
                .and_then(|c| c.default_board);
            if let Some(n) = def {
                n
            } else {
                let boards = list_board_files().map_err(|e| ServerError::internal(e.to_string()))?;
                boards
                    .first()
                    .cloned()
                    .ok_or_else(|| ServerError::bad("No boards found. Create one with `board create <name>`."))?
            }
        }
    };
    if !board_file::board_exists(&name) {
        return Err(ServerError::bad(format!("board '{}' not found", name)));
    }
    Ok(name)
}

fn filter_entries<T>(
    entries: Vec<T>,
    since: &Option<String>,
    limit: Option<usize>,
    at: impl Fn(&T) -> &String,
) -> Vec<T> {
    let entries = match since {
        Some(s) => match DateTime::parse_from_rfc3339(s) {
            Ok(dt) => {
                let utc = dt.with_timezone(&Utc);
                entries
                    .into_iter()
                    .filter(|e| {
                        DateTime::parse_from_rfc3339(at(e))
                            .map(|d| d.with_timezone(&Utc) >= utc)
                            .unwrap_or(true)
                    })
                    .collect()
            }
            Err(_) => entries,
        },
        None => entries,
    };
    match limit {
        Some(n) => entries.into_iter().take(n).collect(),
        None => entries,
    }
}

#[derive(serde::Serialize)]
struct PingResponse {
    status: &'static str,
    timestamp: String,
    version: &'static str,
    uptime_seconds: u64,
    /// Commit the binary was built from, when the build provided one. `None`
    /// means "local build" — never a hardcoded placeholder hash.
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<&'static str>,
}

/// Pure payload builder — the clock is injected so tests need no sleeping.
fn ping_payload(started_at: Instant, now: DateTime<Utc>) -> PingResponse {
    PingResponse {
        status: "ok",
        timestamp: now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        version: env!("CARGO_PKG_VERSION"),
        uptime_seconds: started_at.elapsed().as_secs(),
        build: option_env!("BARK_BUILD_HASH"),
    }
}

async fn ws_handler(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state.tx.clone()))
}

// ── Agent State Helpers ──

/// Load or create the agent registry.
fn load_registry() -> Result<AgentRegistry, ServerError> {
    let agents_path = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents")
        .join("registry.json");
    if agents_path.exists() {
        AgentRegistry::load(&agents_path).map_err(|e| ServerError::internal(e.to_string()))
    } else {
        Ok(AgentRegistry::new())
    }
}

/// Save the agent registry to disk.
fn save_registry(registry: &AgentRegistry) -> Result<(), ServerError> {
    let agents_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents");
    std::fs::create_dir_all(&agents_dir).map_err(|e| ServerError::internal(e.to_string()))?;
    let registry_path = agents_dir.join("registry.json");
    registry
        .save(&registry_path)
        .map_err(|e| ServerError::internal(e.to_string()))
}

/// Update agent state when a task is claimed.
fn agent_start_task(agent_id: &str, task_id: &str) -> Result<(), ServerError> {
    let mut registry = load_registry()?;
    if let Some(agent) = registry.get_mut(agent_id) {
        agent.start_task(task_id);
        save_registry(&registry)?;
    }
    Ok(())
}

fn dispatch_backend_plan(
    board_name: &str,
    card_id: &str,
    backend_name: &str,
    intent_text: &str,
) -> Result<serde_json::Value, String> {
    let b_name = backend_name.to_lowercase();
    let b_tag = format!("agent:{}", b_name);

    let mut card_title = String::new();
    barkcli_core::storage::board_file::update_board(board_name, |b| {
        if let Some(c) = b.cards.iter_mut().find(|c| c.id == card_id) {
            c.labels.retain(|l| !l.starts_with("agent:"));
            c.labels.push(b_tag.clone());
            c.assignee = Some(b_name.clone());
            c.column = "doing".to_string();
            c.touch();
            card_title = c.title.clone();
            Ok(())
        } else {
            Err(anyhow::anyhow!("Card not found"))
        }
    }).map_err(|e| e.to_string())?;

    let mut st = barkcli_core::agent::autopilot::AutopilotState::load(board_name);
    let proposal = st.propose(board_name, card_id, &b_name).map_err(|e| e.to_string())?;
    let _ = st.approve(board_name, card_id, true);

    let plan_ev = barkcli_core::threads::ThreadEvent::new(
        card_id,
        barkcli_core::threads::ThreadEventKind::PlanApproved,
        "barkcli",
        format!("Plan approved with {} child tasks. Dispatched to {}.", proposal.children.len(), b_name),
        Some(serde_json::json!({ "children": proposal.children, "backend": b_name })),
    );
    let _ = barkcli_core::threads::append_event(card_id, &plan_ev);

    if b_name == "board" {
        if let Ok(board) = barkcli_core::storage::board_file::read_board(board_name) {
            if let Ok(mut engine) = barkcli_core::agent::orchestrate::OrchestrationEngine::new(
                board_name,
                barkcli_core::agent::roles::AgentRole::ScrumMaster,
                board,
            ) {
                let _ = engine.run_cycle();
            }
        }
    } else {
        let b_str = b_name.clone();
        let b_board = board_name.to_string();
        let c_id = card_id.to_string();
        let prompt = if intent_text.trim().is_empty() {
            card_title
        } else {
            intent_text.to_string()
        };
        tokio::task::spawn_blocking(move || {
            let backend_parsed = barkcli_core::agent::SessionBackend::parse(&b_str);
            let mut run_opts = barkcli_core::commands::run_cmd::RunOptions::default();
            run_opts.card_id = Some(c_id);
            run_opts.intent = prompt;
            run_opts.board = Some(b_board);
            run_opts.backend = backend_parsed;
            run_opts.yes = true;
            let _ = barkcli_core::commands::run_cmd::run(run_opts);
        });
    }

    Ok(serde_json::to_value(&proposal).unwrap_or(serde_json::json!({ "card_id": card_id })))
}

/// Answer the pending question in a thread.
///
/// The event log is append-only: the question stays where it was asked and an
/// `answer` event with `parent_event_id` closes it. The response carries the
/// continuation prompt so the client can resume the agent immediately; the
/// answer is also readable later by any client, including after a restart.
/// The question that a thread answer belongs to.
///
/// Questions are append-only, so "pending" means: no `answer` event points at
/// it yet. An explicit `question_event_id` wins even when it is already
/// answered — a caller retrying a lost response must not attach the answer to a
/// *different* question that happens to be newer.
fn pending_question_event<'a>(
    events: &'a [barkcli_core::threads::ThreadEvent],
    requested: Option<&str>,
) -> Option<&'a barkcli_core::threads::ThreadEvent> {
    if let Some(requested) = requested {
        return events
            .iter()
            .find(|event| {
                event.kind == barkcli_core::threads::ThreadEventKind::Question
                    && event.id == requested
            });
    }
    let answered: Vec<&str> = events
        .iter()
        .filter(|event| event.kind == barkcli_core::threads::ThreadEventKind::Answer)
        .filter_map(|event| event.parent_event_id.as_deref())
        .collect();
    events
        .iter()
        .rev()
        .filter(|event| event.kind == barkcli_core::threads::ThreadEventKind::Question)
        .find(|event| !answered.iter().any(|id| id == &event.id))
}

fn is_loopback_host(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]")
}

/// The token the server enforces: the explicit one, else a fresh random token.
/// Every bind — loopback included — is authenticated; loopback is not a
/// security boundary against other local processes or browser CSRF.
fn effective_token(_host: &str, token: Option<String>) -> String {
    token.unwrap_or_else(|| {
        format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
    })
}

fn steer_response_body(session_id: &str, guidance: &str) -> serde_json::Value {
    steer_body("session_id", session_id, guidance, Err("no live run with this id".into()))
}

/// Honest steering response: `delivered` is true only when a running
/// provider accepted the text on its live input channel (runtime::live).
fn steer_body(id_key: &str, id: &str, guidance: &str, delivered: Result<(), String>) -> serde_json::Value {
    let mut body = serde_json::json!({ "ok": true, "guidance": guidance });
    body[id_key] = serde_json::Value::String(id.to_string());
    match delivered {
        Ok(()) => {
            body["delivered"] = true.into();
            body["reason"] = "written to the running agent's live input".into();
        }
        Err(why) => {
            body["delivered"] = false.into();
            body["reason"] = format!("no live input channel to the running agent ({why}); guidance recorded in the thread for the next run").into();
        }
    }
    body
}

#[cfg(test)]
mod tests;
