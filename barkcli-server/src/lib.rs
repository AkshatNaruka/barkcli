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
    routing::{delete, get, post, put},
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

    let app = Router::new()
        .route("/api/project", get(project_handler))
        .route("/api/projects", get(projects_handler))
        .route("/api/settings", get(get_settings_handler).put(save_settings_handler))
        .route("/api/ollama/probe", post(ollama_probe_handler))
        .route("/api/project/onboard", post(onboard_project_handler))
        .route("/api/project/init-git", post(init_git_handler))
        .route("/api/hooks", get(hooks_status_handler))
        .route("/api/hooks/install", post(install_hooks_handler))
        .route("/api/boards", get(list_boards_handler))
        .route("/api/board", get(get_board_handler).put(save_board_handler))
        .route("/api/threads", get(list_threads_handler).post(create_thread_handler))
        .route("/api/threads/{id}", get(get_thread_handler).patch(update_thread_handler).delete(delete_thread_handler))
        .route("/api/threads/{id}/fork", post(fork_thread_handler))
        .route("/api/threads/{id}/messages", post(post_thread_message_handler))
        .route("/api/threads/{id}/chat", post(chat_thread_handler))
        .route("/api/threads/{id}/chat/stop", post(stop_chat_handler))
        .route("/api/threads/{id}/answer", post(answer_thread_question_handler))
        .route("/api/threads/{id}/stream", get(stream_thread_handler))
        .route(
            "/api/threads/{id}/runs",
            get(list_thread_runs_handler).post(start_thread_run_handler),
        )
        .route("/api/providers", get(list_providers_handler))
        .route("/api/providers/{id}/probe", post(probe_provider_handler))
        .route("/api/providers/{id}/models", get(provider_models_handler))
        .route("/api/models/sync-status", get(model_sync_status_handler))
        .route("/api/models/sync", post(model_sync_handler))
        .route("/api/models/custom", post(model_custom_handler))
        .route("/api/models/settings", put(model_settings_handler))
        .route("/api/runs/{id}", get(get_run_handler))
        .route("/api/runs/{id}/ancestry", get(run_ancestry_handler))
        .route("/api/runs/{id}/link", post(link_run_handler))
        .route("/api/runs/{id}/verify", post(verify_run_handler))
        .route(
            "/api/contributions",
            get(contributions_handler).post(create_contribution_handler),
        )
        .route("/api/contributions/analyze", get(contributions_handler))
        .route("/api/contributions/duplicates", get(contribution_duplicates_handler))
        .route("/api/runs/{id}/diff", get(run_diff_handler))
        .route("/api/runs/{id}/gate", get(run_gate_handler).post(check_run_handler))
        .route("/api/runs/{id}/context", get(run_context_handler))
        .route("/api/runs/{id}/stop", post(stop_run_handler))
        .route("/api/runs/{id}/steer", post(steer_run_handler))
        .route("/api/runs/{id}/merge", post(merge_run_handler))
        .route("/api/context/preview", post(context_preview_handler))
        .route("/api/sessions/{id}/transcript", get(session_transcript_handler))
        .route("/api/sessions/{id}/stop", post(session_stop_handler))
        .route("/api/sessions/{id}/steer", post(session_steer_handler))
        .route("/api/sessions/{id}/fork", post(session_fork_handler))
        .route("/api/sessions/{id}/eval", get(session_eval_handler))
        .route("/api/tasks/{id}/race", post(task_race_handler))
        .route("/api/tasks/{id}/diff", get(task_diff_handler))
        .route("/api/sprints", get(sprints_handler).post(start_sprint_handler))
        .route("/api/sprints/end", post(end_sprint_handler))
        .route("/api/milestones", get(milestones_handler).post(create_milestone_handler))
        .route("/api/milestones/{id}", axum::routing::patch(update_milestone_handler).delete(delete_milestone_handler))
        .route("/api/milestones/{id}/assign", post(assign_milestone_card_handler))
        .route("/api/milestones/{id}/ship", post(ship_milestone_handler))
        .route("/api/roadmap", get(roadmap_handler))
        .route("/api/merge-trains", get(list_trains_handler).post(plan_train_handler))
        .route("/api/merge-trains/{id}", get(get_train_handler))
        .route("/api/merge-trains/{id}/run", post(run_train_handler))
        .route("/api/gate/check", post(gate_check_handler))
        .route("/api/worktrees", get(worktrees_handler))
        .route("/api/worktrees/inventory", get(worktree_inventory_handler))
        .route("/api/worktrees/cleanup", post(worktree_cleanup_handler))
        .route("/api/worktrees/{slug}/checkpoint", post(worktree_checkpoint_handler))
        .route("/api/health", get(health_handler))
        .route("/api/proxy", get(browser_proxy_handler))
        .route("/api/dev-servers", get(dev_servers_handler))
        .route("/api/voice/status", get(voice_status_handler))
        .route("/api/voice/start", post(voice_start_handler))
        .route("/api/voice/stop", post(voice_stop_handler))
        .route("/api/voice/cancel", post(voice_cancel_handler))
        .route("/api/voice/transcribe", post(voice_transcribe_handler))
        .route("/api/agent-loop/tools", get(agent_loop_tools_handler))
        .route("/api/history", get(history_handler))
        .route("/api/sessions", get(sessions_handler))
        .route("/api/sessions/stats", get(session_stats_handler))
        .route("/api/agenda", get(agenda_handler))
        .route("/api/reports", get(reports_handler))
        .route("/api/usage", get(usage_handler))
        .route("/api/run/live", get(run_live_handler))
        .route("/api/context", get(context_handler))
        .route("/api/context/sync", post(sync_context_handler))
        .route("/api/context/clear", post(clear_context_handler))
        .route("/api/context/file", get(context_file_handler))
        .route("/api/context/file/digest", post(context_file_digest_handler))
        .route("/api/context/wire", post(context_wire_handler))
        .route("/api/code", get(code_handler))
        .route("/api/config", get(config_handler))
        // Review, repository, editor, and ship actions (M4)
        .route("/api/reviews/{id}", get(review_state_handler))
        .route("/api/reviews/{id}/viewed", post(review_viewed_handler))
        .route(
            "/api/reviews/{id}/comments",
            post(review_add_comment_handler),
        )
        .route(
            "/api/reviews/{id}/comments/{comment_id}",
            delete(review_delete_comment_handler),
        )
        .route(
            "/api/reviews/{id}/comments/{comment_id}/resolve",
            post(review_resolve_comment_handler),
        )
        .route("/api/runs/{id}/request-changes", post(request_changes_handler))
        .route("/api/runs/{id}/ask", post(ask_about_run_handler))
        // Trust layer: receipts, guard, review queue (SPEC-007)
        .route("/api/receipts", get(list_receipts_handler))
        .route("/api/receipts/{id}", get(get_receipt_handler))
        .route("/api/receipts/{id}/verify", post(verify_receipt_handler))
        .route("/api/guard/scan", post(guard_scan_handler))
        .route("/api/review/queue", get(review_queue_handler))
        .route("/api/review/count", get(review_count_handler))
        .route("/api/editor/detect", get(editor_detect_handler))
        .route("/api/open", post(open_file_handler))
        .route("/api/repo/tree", get(repo_tree_handler))
        .route("/api/repo/file", get(repo_file_handler))
        .route("/api/exec", post(exec_handler))
        .route("/api/exec/stream", post(exec_stream_handler))
        .route("/api/rules", get(list_rules_handler).post(add_rule_handler))
        .route("/api/rules/{title}", delete(delete_rule_handler))
        .route(
            "/api/schedules",
            get(list_schedules_handler).post(add_schedule_handler),
        )
        .route("/api/schedules/{id}", delete(delete_schedule_handler))
        .route("/api/schedules-run-due", post(run_schedules_handler))
        .route("/api/git/status", get(git_status_handler))
        .route("/api/git/diff", get(git_working_diff_handler))
        .route("/api/git/worktrees", get(git_worktrees_handler))
        .route("/api/git/commit", post(git_commit_handler))
        .route("/api/git/push", post(git_push_handler))
        .route("/api/git/merge", post(git_merge_handler))
        .route("/api/git/pr", post(git_pr_handler))
        .route("/api/git/pull-requests", get(git_list_prs_handler))
        .route("/api/git/pull-requests/{number}", get(git_get_pr_handler))
        // Liveness probe (public — see `auth_layer`); no disk access.
        .route("/api/ping", get(ping_handler))
        .route("/api/auth/session", get(auth_session_handler))
        // Management layer endpoints
        .route("/api/tasks", get(list_tasks_handler).post(create_task_handler))
        .route(
            "/api/tasks/{task_id}",
            get(get_task_handler)
                .put(update_task_handler)
                .delete(delete_task_handler),
        )
        .route("/api/tasks/{task_id}/claim", post(claim_task_handler))
        .route("/api/tasks/{task_id}/complete", post(complete_task_handler))
        .route("/api/tasks/{task_id}/fail", post(fail_task_handler))
        .route("/api/tasks/create-and-run", post(create_and_run_task_handler))
        .route("/api/board/cards/{card_id}/plan-and-run", post(card_plan_and_run_handler))
        .route("/api/agents", get(list_agents_handler).post(register_agent_handler))
        .route(
            "/api/agents/{agent_id}",
            get(get_agent_handler).delete(delete_agent_handler),
        )
        .route("/api/agents/{agent_id}/status", get(agent_status_handler))
        .route("/api/roles", get(list_roles_handler))
        .route(
            "/api/agents/profiles",
            get(list_profiles_handler).post(save_profile_handler),
        )
        .route("/api/agents/profiles/default", post(default_team_handler))
        .route(
            "/api/agents/profiles/{profile_id}/status",
            post(profile_status_handler),
        )
        .route("/api/agents/assign", post(assign_agent_handler))
        .route("/api/orchestra", get(orchestra_snapshot_handler))
        .route("/api/orchestra/tick", post(orchestra_tick_handler))
        .route("/api/orchestra/plans", post(create_orchestra_plan_handler))
        .route(
            "/api/orchestra/plans/{plan_id}",
            get(get_orchestra_plan_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/approve",
            post(approve_orchestra_plan_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/dispatch",
            post(dispatch_orchestra_plan_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/cancel",
            post(cancel_orchestra_plan_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/assign",
            post(assign_orchestra_task_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/assignments",
            get(orchestra_task_assignments_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/tasks/{task_id}/retry",
            post(retry_orchestra_task_handler),
        )
        .route(
            "/api/orchestra/plans/{plan_id}/questions/{question_id}/answer",
            post(answer_orchestra_question_handler),
        )
        .route("/api/runs/{id}/approve", post(approve_run_handler))
        .route("/api/runs/{id}/answer", post(answer_run_handler))
        .route("/api/orchestrate/next", post(orchestrate_next_handler))
        .route("/api/orchestrate/cycle", post(orchestrate_cycle_handler))
        .route("/api/orchestrate/status", get(orchestrate_status_handler))
        // Memory endpoints
        .route("/api/memory", get(list_memory_handler).post(add_memory_handler))
        .route("/api/memory/{id}", delete(delete_memory_handler))
        .route("/api/memory/stats", get(memory_stats_handler))
        .route("/api/memory/fact", post(add_fact_handler))
        .route("/api/memory/facts", get(list_facts_handler))
        .route("/api/memory/ingest", post(ingest_memory_handler))
        .route("/api/memory/consolidate", post(consolidate_memory_handler))
        // Brain graph endpoints
        .route("/api/brain", get(brain_graph_handler))
        .route("/api/brain/node/{id}", get(brain_node_handler))
        // Specs endpoints
        .route("/api/specs", get(list_specs_handler).post(create_spec_handler))
        .route("/api/specs/coverage", get(specs_coverage_handler))
        .route(
            "/api/specs/{spec_id}",
            get(get_spec_handler)
                .put(update_spec_handler)
                .delete(delete_spec_handler),
        )
        .route("/api/specs/{spec_id}/requirements", post(add_requirement_handler))
        .route(
            "/api/specs/{spec_id}/requirements/{req_id}",
            put(update_requirement_handler),
        )
        .route("/api/specs/{spec_id}/trace", get(trace_spec_handler))
        .route("/api/specs/scan-stale", post(scan_stale_handler))
        // Checkpoint endpoints
        .route("/api/checkpoints", get(list_checkpoints_handler).post(save_checkpoint_handler))
        .route("/api/checkpoints/{id}/restore", post(restore_checkpoint_handler))
        // Undo/Diff/Blame endpoints
        .route("/api/undo", post(undo_handler))
        .route("/api/diff", get(diff_handler))
        .route("/api/blame/{card_id}", get(blame_handler))
        .route("/api/snapshot", post(snapshot_handler))
        // Import/Export endpoints
        .route("/api/export", get(export_handler))
        .route("/api/import", post(import_handler))
        // Validate/Doctor endpoints
        .route("/api/validate", get(validate_handler))
        .route("/api/doctor", post(doctor_handler))
        // Board CRUD
        .route("/api/boards/create", post(create_board_handler))
        .route("/api/boards/{name}", delete(delete_board_handler))
        // Card comments
        .route("/api/board/cards/{card_id}/comments", post(add_comment_handler))
        // Mind endpoints (SPEC-004 R2)
        .route("/api/mind", get(mind_snapshot_handler))
        .route("/api/mind/digest", get(mind_digest_handler))
        // Autopilot endpoints (agent-driven loop with human gates)
        .route("/api/autopilot/status", get(autopilot_status_handler))
        .route("/api/intake", post(intake_handler))
        .route("/api/autopilot/propose", post(autopilot_propose_handler))
        .route("/api/autopilot/approve", post(autopilot_approve_handler))
        .route("/api/autopilot/reject", post(autopilot_reject_handler))
        .route("/api/review", post(review_handler))

        // Smart History Bundles
        .route("/api/bundles", get(list_bundles_handler))
        .route("/api/bundles/scan", post(scan_bundles_handler))
        .route("/api/bundles/tree", get(bundle_tree_handler))
        .route("/api/bundles/export", get(export_bundles_handler))
        .route("/api/bundles/export-branch", post(export_branch_handler))
        .route("/api/bundles/{id}", get(get_bundle_handler).delete(delete_bundle_handler))
        .route("/api/bundles/{id}/approve", post(approve_bundle_handler))
        .route("/api/bundles/{id}/reject", post(reject_bundle_handler))
        .route("/api/bundles/{id}/seal", post(seal_bundle_handler))
        .route("/api/bundles/{id}/rename", put(rename_bundle_handler))
        .route("/api/bundles/merge", post(merge_bundles_handler))
        .route("/api/bundles/split", post(split_bundle_handler))
        .route("/api/bundles/move", post(move_commit_handler))
        // Git history & visualizer
        .route("/api/git/commits", get(git_commits_handler))
        .route("/api/git/diff/{sha}", get(git_diff_handler))
        .route("/api/git/assign", post(git_assign_handler))
        // Skills endpoints (SPEC-004 R2)
        .route("/api/skills", get(list_skills_handler).post(create_skill_handler))
        .route("/api/skills/remote", get(remote_skills_handler))
        .route("/api/skills/remote/{id}/preview", get(remote_skill_preview_handler))
        .route("/api/skills/remote/import", post(import_remote_skill_handler))
        .route("/api/skills/install", post(install_skills_handler))
        .route("/api/skills/discover", get(discover_skills_handler))
        .route("/api/skills/discover/import", post(import_discovered_skill_handler))
        .route("/api/toolchain", get(toolchain_handler))
        .route(
            "/api/skills/{id}",
            get(get_skill_handler)
                .patch(update_skill_handler)
                .delete(delete_skill_handler),
        )
        // Documentation endpoints
        .route("/api/docs", get(list_docs_handler))
        .route("/api/docs/{file}", get(get_doc_handler))
        .route("/ws", get(ws_handler));

    let app = attach_static_fallback(
        app,
        static_dir("web/dist"),
        static_dir("vscode-extension/dist"),
    )
    .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
    .with_state(state.clone());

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

fn missing_static_assets_response() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        "BarkCLI web UI assets were not found next to the barkcli binary.\n\
         Set BARKCLI_WEB_DIST to a trusted web/dist directory to serve the UI.\n",
    )
        .into_response()
}

fn attach_static_fallback(
    router: Router<Arc<AppState>>,
    web_dist: Option<std::path::PathBuf>,
    vscode_dist: Option<std::path::PathBuf>,
) -> Router<Arc<AppState>> {
    match (web_dist, vscode_dist) {
        (Some(web), Some(vscode)) => {
            router.fallback_service(ServeDir::new(web).fallback(ServeDir::new(vscode)))
        }
        (Some(web), None) => router.fallback_service(ServeDir::new(web)),
        (None, Some(vscode)) => router.fallback_service(ServeDir::new(vscode)),
        (None, None) => router.fallback(|| async { missing_static_assets_response() }),
    }
}

/// Locate a static asset directory from trusted sources only: an explicit
/// `BARKCLI_WEB_DIST` override (for `web/dist`) or paths adjacent to the
/// running executable (including macOS `Contents/Resources`).
///
/// Never inspects `std::env::current_dir()`, so an untrusted project directory
/// containing `web/dist` or `vscode-extension/dist` cannot inject HTML or
/// JavaScript into the authenticated localhost origin.
fn static_dir(rel: &str) -> Option<std::path::PathBuf> {
    let web_dist_override = (rel == "web/dist")
        .then(|| std::env::var_os("BARKCLI_WEB_DIST").map(std::path::PathBuf::from))
        .flatten();
    let exe = std::env::current_exe().ok();
    static_dir_from(rel, web_dist_override.as_deref(), exe.as_deref())
}

fn static_dir_from(
    rel: &str,
    web_dist_override: Option<&std::path::Path>,
    exe: Option<&std::path::Path>,
) -> Option<std::path::PathBuf> {
    if rel == "web/dist" {
        if let Some(path) = web_dist_override {
            if path.is_dir() {
                return Some(path.to_path_buf());
            }
        }
    }

    if let Some(exe) = exe {
        let mut dir = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            let Some(current) = dir else { break };
            let candidate = current.join(rel);
            if candidate.is_dir() {
                return Some(candidate);
            }
            // macOS bundle: Contents/MacOS/barkcli → Contents/Resources/...
            let resources = current.join("..").join("Resources").join(rel);
            if resources.is_dir() {
                return Some(resources);
            }
            dir = current.parent().map(|p| p.to_path_buf());
        }
    }

    None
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
