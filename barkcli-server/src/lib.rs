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

mod routes;
mod state;
#[allow(unused_imports)]
use routes::{agents::*, boards::*, bundles::*, checkpoints::*, git::*, memory::*, orchestration::*, project::*, review::*, runs::*, specs::*, threads::*};
use state::*;

#[allow(dead_code)]
static INDEX_HTML_FALLBACK: &str = include_str!("./index.html");

static RELOAD_VERSION: AtomicU64 = AtomicU64::new(1);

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
    // Auto-init: create .board/ if it doesn't exist
    auto_init().await;
    register_recent_project_root(&project_root_or_cwd());
    reconcile_runtime_runs();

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
        code_cache: Arc::new(Mutex::new(None)),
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
        .route("/api/editor/detect", get(editor_detect_handler))
        .route("/api/open", post(open_file_handler))
        .route("/api/repo/tree", get(repo_tree_handler))
        .route("/api/repo/file", get(repo_file_handler))
        .route("/api/exec", post(exec_handler))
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
        .route("/ws", get(ws_handler))
        .fallback_service(ServeDir::new(static_dir("web/dist")).fallback(
            // Fallback to old VS Code extension assets.
            ServeDir::new(static_dir("vscode-extension/dist")),
        ))
        .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
        .with_state(state.clone());

    let watch_tx = tx.clone();
    let watch_board_name = board_name.map(|s| s.to_string());
    tokio::spawn(async move {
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

    let loopback = host == "127.0.0.1" || host == "localhost" || host == "::1";
    if !loopback {
        eprintln!(
            "warning: binding to {} — the board API is exposed on your network.\n\
             warning: use `--token <token>` to require an access token.",
            host
        );
    }
    if let Some(t) = &state.token {
        eprintln!("note: API access requires token '{}'", t);
    }

    let addr = format!("{}:{}", host, port);
    // Bind first so port 0 (desktop / tests) reports the real port, and a
    // failed bind never announces a URL that is not listening.
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .context(format!("failed to bind to {}", addr))?;
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(port);
    println!("Board server listening on http://localhost:{}", port);

    if open_browser {
        let url = match &state.token {
            Some(t) => format!("http://localhost:{}/?token={}", port, t),
            None => format!("http://localhost:{}", port),
        };
        if let Err(e) = open::that(url) {
            eprintln!("Failed to open browser: {}", e);
        }
    }

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .context("server error")?;

    Ok(())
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

/// Auto-initialize `.board/` directory and create a default board if needed.
async fn auto_init() {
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

fn broadcast_contribution(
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

fn reconcile_runtime_runs() {
    let Ok(store) = barkcli_core::runtime::RuntimeStore::from_project() else {
        return;
    };
    for mut run in store.list_runs(None).unwrap_or_default() {
        if run.status.is_terminal() {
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

fn project_root_or_cwd() -> std::path::PathBuf {
    barkcli_core::storage::board_dir::find_project_root()
        .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default())
}

// ── Security middleware ──

async fn auth_layer(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    // Static assets (index.html, js, css) are public — the app carries the
    // token on its own /api requests. Protect only data + websocket routes.
    let path = req.uri().path();
    // `/api/ping` is the one public API route: uptime monitors cannot carry a
    // token, and the payload (time, version, uptime) holds no project data.
    // Exact literal, not a prefix, so it cannot widen to `/api/ping/...`.
    let is_protected =
        path == "/ws" || (path.starts_with("/api/") && path != "/api/ping");
    if !is_protected {
        return Ok(next.run(req).await);
    }

    // Token check (when configured): Authorization: Bearer <token> or ?token=
    if let Some(expected) = &state.token {
        let mut ok = false;
        if let Some(ah) = req.headers().get(header::AUTHORIZATION) {
            if let Ok(s) = ah.to_str() {
                if let Some(bearer) = s.strip_prefix("Bearer ") {
                    ok = const_eq(bearer, expected);
                }
            }
        }
        if !ok {
            if let Some(q) = req.uri().query() {
                for pair in q.split('&') {
                    if let Some((k, v)) = pair.split_once('=') {
                        if k == "token" {
                            let decoded = percent_decode(v);
                            if const_eq(&decoded, expected) {
                                ok = true;
                                break;
                            }
                        }
                    }
                }
            }
        }
        if !ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "unauthorized: missing or invalid token"})),
            )
                .into_response());
        }
    }

    // Same-origin check: strictly enforced whenever an Origin header is present
    // to prevent cross-origin drive-by CSRF / execution from malicious sites targeting localhost.
    if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_authority = origin
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("");
        let host_hdr = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !origin_authority.is_empty()
            && !host_hdr.is_empty()
            && !is_allowed_origin(origin_authority, host_hdr, &state.host)
        {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "cross-origin request rejected"})),
            )
                .into_response());
        }
    }

    Ok(next.run(req).await)
}

fn is_allowed_origin(origin_authority: &str, host_hdr: &str, server_host: &str) -> bool {
    if origin_authority.is_empty() || host_hdr.is_empty() {
        return false;
    }
    if origin_authority == host_hdr {
        return true;
    }
    let (orig_host, orig_port) = split_host_port(origin_authority);
    let (hdr_host, hdr_port) = split_host_port(host_hdr);

    if orig_host == server_host && orig_port == hdr_port {
        return true;
    }

    // Allow loopback host aliases with the same port (e.g. localhost:4321 and 127.0.0.1:4321)
    let is_orig_loopback = orig_host == "localhost" || orig_host == "127.0.0.1" || orig_host == "::1" || orig_host == "[::1]";
    let is_hdr_loopback = hdr_host == "localhost" || hdr_host == "127.0.0.1" || hdr_host == "::1" || hdr_host == "[::1]";

    if is_orig_loopback && is_hdr_loopback {
        return orig_port == hdr_port;
    }

    false
}

fn split_host_port(authority: &str) -> (&str, Option<&str>) {
    if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    }
}

fn const_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut acc: u8 = 0;
    for (x, y) in a.bytes().zip(b.bytes()) {
        acc |= x ^ y;
    }
    acc == 0
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// B5.3: coarse route scope classification for centralized authz (design/enforcement
/// increments follow). Not enforced globally yet — see docs/security/AUTHZ_MATRIX.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // wired into middleware enforcement in B5.3+ increments
enum AuthScope {
    Public,
    Read,
    Operate,
    Maintain,
    Exec,
}

#[allow(dead_code)] // wired into middleware enforcement in B5.3+ increments
fn route_scope(method: &str, path: &str) -> AuthScope {
    if path == "/api/ping" {
        return AuthScope::Public;
    }
    if path == "/api/exec" || path == "/api/open" {
        return AuthScope::Exec;
    }
    if path.starts_with("/api/git/commit")
        || path.starts_with("/api/git/push")
        || path.starts_with("/api/git/merge")
        || path == "/api/git/pr"
        || path.starts_with("/api/git/pr/")
        || path.starts_with("/api/git/assign")
        || path.starts_with("/api/project/init-git")
        || path.starts_with("/api/hooks/install")
    {
        return AuthScope::Exec;
    }
    if path.starts_with("/api/repo/") {
        return AuthScope::Read;
    }
    let m = method.to_ascii_uppercase();
    if matches!(m.as_str(), "GET" | "HEAD" | "OPTIONS") {
        return AuthScope::Read;
    }
    if path.contains("/merge") || path.contains("/approve") || path.contains("/request-changes") {
        return AuthScope::Maintain;
    }
    if path.contains("/stop")
        || path.contains("/steer")
        || path.contains("/fork")
        || path.contains("/chat")
        || path.contains("/claim")
        || path.contains("/complete")
        || path.contains("/fail")
    {
        return AuthScope::Operate;
    }
    AuthScope::Maintain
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

async fn handle_socket(socket: WebSocket, tx: broadcast::Sender<String>) {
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

#[derive(Debug)]
struct ServerError {
    message: String,
    status: StatusCode,
}

impl ServerError {
    fn bad(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: StatusCode::BAD_REQUEST }
    }
    fn internal(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: StatusCode::INTERNAL_SERVER_ERROR }
    }
}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        (self.status, Json(serde_json::json!({"error": self.message}))).into_response()
    }
}

async fn watch_board_files(tx: broadcast::Sender<String>, board_name: Option<String>) {
    use notify::{Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
    use std::sync::mpsc;

    let board_dir = match barkcli_core::storage::board_dir::find_project_root() {
        Ok(dir) => dir, Err(_) => return,
    };
    let (watch_tx, watch_rx) = mpsc::channel::<Result<Event, notify::Error>>();
    let mut watcher: RecommendedWatcher = match Watcher::new(watch_tx, Config::default()) {
        Ok(w) => w, Err(_) => return,
    };
    // Watch both the project root (for .board files) and .board/ dir (for metadata)
    if let Err(e) = watcher.watch(&board_dir, RecursiveMode::NonRecursive) {
        eprintln!("Failed to watch board directory: {}", e); return;
    }
    let board_meta_dir = board_dir.join(".board");
    if board_meta_dir.exists() {
        let _ = watcher.watch(&board_meta_dir, RecursiveMode::Recursive);
    }
    for event in watch_rx {
        match event {
            Ok(Event { kind: EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_), paths, .. }) => {
                let mut should_reload = false;
                for path in &paths {
                    if let Some(path_str) = path.to_str() {
                        if path_str.contains(".board/worktrees") || path_str.contains(".board/locks") {
                            continue;
                        }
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
                    if let Some(path_str) = path.to_str() {
                        if path_str.contains(".board/") && (
                            path_str.ends_with(".json") ||
                            path_str.ends_with(".jsonl") ||
                            path_str.ends_with(".yaml")
                        ) {
                            should_reload = true;
                        }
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
async fn context_reconciler_loop(board_name: Option<String>) {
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
fn evidence_fingerprint() -> u64 {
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

fn walk_evidence(dir: &std::path::Path, depth: u8, h: &mut std::collections::hash_map::DefaultHasher) {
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

fn stamp_file(path: &std::path::Path, h: &mut std::collections::hash_map::DefaultHasher) {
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
async fn reconcile_context_files(board_name: &Option<String>) {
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

fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME").map(std::path::PathBuf::from)
}

/// Cross-project registry. The desktop shell keeps its own recents in
/// `app.json`; the CLI/server keeps `~/.barkcli/recent-projects.json` so a
/// browser session can still see threads from other folders it has opened.
fn recent_projects_registry_path() -> Option<std::path::PathBuf> {
    home_dir().map(|home| home.join(".barkcli").join("recent-projects.json"))
}

/// Remember a project root the server has served. Best-effort: a read-only
/// home directory must never keep the server from starting.
fn register_recent_project_root(root: &std::path::Path) {
    let Some(path) = recent_projects_registry_path() else {
        return;
    };
    if !root.is_dir() {
        return;
    }
    let mut roots: Vec<String> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|content| serde_json::from_str::<Vec<String>>(&content).ok())
        .unwrap_or_default();
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let display = canonical.display().to_string();
    roots.retain(|entry| entry != &display);
    roots.insert(0, display);
    roots.truncate(24);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(content) = serde_json::to_string_pretty(&roots) {
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, content).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }
}

/// Read recent project paths saved by the desktop shell (`~/Library/Application Support/barkcli/app.json`)
/// plus the server-side registry. Root lists are de-duplicated.
fn read_desktop_recent_project_roots() -> Vec<std::path::PathBuf> {
    let mut roots = Vec::new();
    let Some(home) = home_dir() else {
        return roots;
    };
    let candidates = [
        home.join("Library")
            .join("Application Support")
            .join("barkcli")
            .join("app.json"),
        home.join(".config").join("barkcli").join("app.json"),
    ];
    for candidate in candidates {
        if let Ok(content) = std::fs::read_to_string(&candidate) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(&content) {
                if let Some(recent) = json.get("recent").and_then(|v| v.as_array()) {
                    for entry in recent {
                        if let Some(p) = entry.get("path").and_then(|v| v.as_str()) {
                            let pb = std::path::PathBuf::from(p);
                            if pb.is_dir() && !roots.contains(&pb) {
                                roots.push(pb);
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(path) = recent_projects_registry_path() {
        if let Ok(content) = std::fs::read_to_string(path) {
            if let Ok(entries) = serde_json::from_str::<Vec<String>>(&content) {
                for entry in entries {
                    let pb = std::path::PathBuf::from(entry);
                    if pb.is_dir() && !roots.contains(&pb) {
                        roots.push(pb);
                    }
                }
            }
        }
    }
    roots
}

fn project_display_name(root: &std::path::Path) -> String {
    if root
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == "scratch")
        && root
            .parent()
            .and_then(|parent| parent.file_name())
            .and_then(|name| name.to_str())
            .is_some_and(|name| name == ".barkcli")
    {
        return "No project".to_string();
    }
    root.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("project")
        .to_string()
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

fn steer_response_body(session_id: &str, guidance: &str) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "delivered": false,
        "reason": "no live input channel to the running agent; guidance recorded in the thread for the next run",
        "session_id": session_id,
        "guidance": guidance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;
    use tower::ServiceExt;

    /// Every `.route(path, methods)` in the production router assembly, one
    /// normalized line each, sorted. Pins paths *and* handler bindings so the
    /// server split (M4b) is provably a pure move.
    fn route_table_from_source(src: &str) -> Vec<String> {
        let start = src.find("pub async fn run_with_shutdown").expect("router fn");
        let body = &src[start..];
        let end = body.find("\n}\n").expect("router fn end");
        let body = &body[..end];
        let mut out = Vec::new();
        let mut rest = body;
        while let Some(i) = rest.find(".route(") {
            let after = &rest[i + ".route(".len()..];
            let mut depth = 1usize;
            let mut j = 0usize;
            for (k, c) in after.char_indices() {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            j = k;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let inner: String = after[..j].split_whitespace().collect::<Vec<_>>().join(" ");
            out.push(inner);
            rest = &after[j..];
        }
        out.sort();
        out
    }

    #[test]
    fn route_table_snapshot() {
        let routes = route_table_from_source(include_str!("lib.rs")).join("\n") + "\n";
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/route_table.snapshot");
        if std::env::var_os("BARK_UPDATE_SNAPSHOT").is_some() {
            std::fs::write(path, &routes).unwrap();
        }
        let expected = std::fs::read_to_string(path).expect("committed snapshot");
        assert_eq!(routes, expected, "route table changed; if intended, rerun with BARK_UPDATE_SNAPSHOT=1");
        assert!(routes.lines().count() >= 200, "parser found too few routes");
    }

    #[test]
    fn steer_reports_not_delivered() {
        let body = steer_response_body("sess-x", "focus on tests");
        assert_eq!(body["delivered"], false);
        assert!(body["reason"].as_str().unwrap().contains("no live input channel"));
        assert_eq!(body["guidance"], "focus on tests");
    }

    fn test_state(token: Option<&str>) -> Arc<AppState> {
        let (tx, _) = broadcast::channel(8);
        let (thread_tx, _) = broadcast::channel(8);
        Arc::new(AppState {
            board_name: None,
            host: "127.0.0.1".into(),
            token: token.map(str::to_string),
            tx,
            thread_tx,
            code_cache: Arc::new(Mutex::new(None)),
            chat: Arc::new(StdMutex::new(HashMap::new())),
            voice_recording: Arc::new(StdMutex::new(None)),
            started_at: Instant::now(),
        })
    }

    /// The real auth middleware around the ping route plus a protected control
    /// route, so the public-route exemption is exercised, not just the handler.
    fn test_router(state: Arc<AppState>) -> Router {
        Router::new()
            .route("/api/ping", get(ping_handler))
            .route("/api/config", get(|| async { "config" }))
            // B5.4: representative high-risk surfaces (dummy handlers; auth_layer exercised)
            .route("/api/exec", post(|| async { "exec-ok" }))
            .route("/api/repo/file", get(|| async { "repo-ok" }))
            .route("/api/git/push", post(|| async { "push-ok" }))
            .route("/ws", get(|| async { "ws-ok" }))
            .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
            .with_state(state)
    }

    fn get_request(uri: &str) -> Request {
        Request::builder()
            .uri(uri)
            .body(axum::body::Body::empty())
            .unwrap()
    }

    #[test]
    fn pending_question_event_prefers_the_newest_unanswered_question() {
        use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

        let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "first?", None);
        let mut answer = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "yes", None);
        answer.parent_event_id = Some(asked.id.clone());
        let newer = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "second?", None);

        let events = vec![asked.clone(), answer, newer.clone()];
        let pending = pending_question_event(&events, None).expect("a pending question");
        assert_eq!(pending.id, newer.id);

        // An explicit id wins over "newest", so a retry cannot land elsewhere.
        let explicit = pending_question_event(&events, Some(&asked.id)).expect("explicit question");
        assert_eq!(explicit.id, asked.id);
    }

    #[test]
    fn pending_question_event_is_none_when_everything_is_answered() {
        use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

        let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "q?", None);
        let mut answer = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "a", None);
        answer.parent_event_id = Some(asked.id.clone());

        let events = vec![asked, answer];
        assert!(pending_question_event(&events, None).is_none());
    }

    #[test]
    fn pending_question_event_ignores_a_non_question_reply_and_unknown_ids() {
        use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

        let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "q?", None);
        let mut stray = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "a", None);
        stray.parent_event_id = Some("evt_missing".into());

        let events = vec![asked.clone(), stray];
        assert_eq!(pending_question_event(&events, None).map(|e| e.id.clone()), Some(asked.id));
        assert!(pending_question_event(&events, Some("evt_nope")).is_none());
    }

    #[test]
    fn ping_payload_matches_contract() {
        let now = DateTime::parse_from_rfc3339("2026-10-26T12:41:07.412900Z")
            .unwrap()
            .with_timezone(&Utc);
        let payload = ping_payload(Instant::now(), now);

        assert_eq!(payload.status, "ok");
        assert_eq!(payload.version, env!("CARGO_PKG_VERSION"));
        // Exactly millisecond precision, UTC, `Z` suffix.
        assert_eq!(payload.timestamp, "2026-10-26T12:41:07.412Z");
        assert!(payload.timestamp.ends_with('Z'));

        let parsed = DateTime::parse_from_rfc3339(&payload.timestamp).unwrap();
        assert_eq!(parsed.timestamp_millis(), now.timestamp_millis());
        assert_eq!(payload.uptime_seconds, 0);
    }

    #[tokio::test]
    async fn ping_route_is_public_and_uncacheable() {
        let app = test_router(test_state(Some("secret")));
        let res = app.oneshot(get_request("/api/ping")).await.unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );

        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["status"], "ok");
        assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
        assert!(value["uptime_seconds"].is_u64());
        let timestamp = value["timestamp"].as_str().unwrap();
        assert!(DateTime::parse_from_rfc3339(timestamp).is_ok());
        assert!(timestamp.ends_with('Z'));
    }

    #[tokio::test]
    async fn ping_exemption_does_not_leak_to_other_api_routes() {
        let app = test_router(test_state(Some("secret")));
        let res = app.oneshot(get_request("/api/config")).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn ping_exemption_is_exact_literal_not_a_prefix() {
        // `/api/ping/...` must stay protected so the public exemption cannot be
        // widened into a hole for future sub-routes.
        for uri in ["/api/ping/", "/api/ping/extra", "/api/pingx"] {
            let app = test_router(test_state(Some("secret")));
            let res = app.oneshot(get_request(uri)).await.unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{} leaked", uri);
        }
    }

    #[tokio::test]
    async fn ping_ignores_a_bogus_token_query_param() {
        // Public means public: a stale `?token=` from a browser must not 401.
        let app = test_router(test_state(Some("secret")));
        let res = app
            .oneshot(get_request("/api/ping?token=stale"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn ping_timestamp_is_the_current_time() {
        let app = test_router(test_state(Some("secret")));
        let before = Utc::now();
        let res = app.oneshot(get_request("/api/ping")).await.unwrap();
        let after = Utc::now();

        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let ts = DateTime::parse_from_rfc3339(value["timestamp"].as_str().unwrap())
            .unwrap()
            .with_timezone(&Utc);

        // Freshly stamped, not a cached/constant value, and not in the future.
        // The payload truncates to milliseconds, so allow 1 ms of rounding.
        assert!(
            ts.timestamp_millis() >= before.timestamp_millis() - 1,
            "timestamp {} predates the request",
            ts
        );
        assert!(
            ts.timestamp_millis() <= after.timestamp_millis(),
            "timestamp {} is in the future",
            ts
        );
        assert!((after - ts).num_seconds() < 1);
    }

    #[tokio::test]
    async fn ping_uptime_reflects_process_age() {
        let started = Instant::now()
            .checked_sub(std::time::Duration::from_secs(90))
            .expect("platform clock supports subtraction");
        let payload = ping_payload(started, Utc::now());
        assert!(
            payload.uptime_seconds >= 90,
            "uptime {} should count from process start",
            payload.uptime_seconds
        );
    }

    #[tokio::test]
    async fn ping_head_returns_headers_only() {
        // Uptime monitors often probe with HEAD; axum's `get` route serves it.
        let app = test_router(test_state(Some("secret")));
        let req = Request::builder()
            .method("HEAD")
            .uri("/api/ping")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();

        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(header::CACHE_CONTROL).unwrap(),
            "no-store"
        );
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        assert!(body.is_empty(), "HEAD must not carry a body");
    }

    #[tokio::test]
    async fn cross_origin_csrf_rejected_on_localhost() {
        let app = test_router(test_state(None));
        let req = Request::builder()
            .method("POST")
            .uri("/api/config")
            .header(header::HOST, "localhost:4321")
            .header(header::ORIGIN, "http://evil.com")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn loopback_origin_accepted_on_localhost() {
        let app = test_router(test_state(None));
        let req = Request::builder()
            .method("GET")
            .uri("/api/config")
            .header(header::HOST, "localhost:4321")
            .header(header::ORIGIN, "http://127.0.0.1:4321")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    /// B5.1 / N5: invalid bearer token must not access protected API when token is configured.
    #[tokio::test]
    async fn protected_route_rejects_invalid_bearer_token() {
        let app = test_router(test_state(Some("secret")));
        let req = Request::builder()
            .method("GET")
            .uri("/api/config")
            .header(header::AUTHORIZATION, "Bearer wrong")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// B5.1 / N6: valid bearer token grants access to protected API.
    #[tokio::test]
    async fn protected_route_accepts_valid_bearer_token() {
        let app = test_router(test_state(Some("secret")));
        let req = Request::builder()
            .method("GET")
            .uri("/api/config")
            .header(header::AUTHORIZATION, "Bearer secret")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    /// B5.2 / N7: query token accepted for compatibility (transitional; leaks via URL/logs).
    #[tokio::test]
    async fn protected_route_accepts_valid_query_token_transitional() {
        let app = test_router(test_state(Some("secret")));
        let res = app
            .oneshot(get_request("/api/config?token=secret"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    /// B5.4 / N10: high-risk exec surface requires auth when token is configured.
    #[tokio::test]
    async fn sensitive_exec_rejects_without_token() {
        let app = test_router(test_state(Some("secret")));
        let req = Request::builder()
            .method("POST")
            .uri("/api/exec")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// B5.4: repo read and git mutation surfaces require auth when token is configured.
    #[tokio::test]
    async fn sensitive_repo_and_git_mutation_reject_without_token() {
        let app = test_router(test_state(Some("secret")));
        let res = app.oneshot(get_request("/api/repo/file")).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

        let app = test_router(test_state(Some("secret")));
        let req = Request::builder()
            .method("POST")
            .uri("/api/git/push")
            .body(axum::body::Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    /// B5.5 / N9: websocket upgrade path is protected by auth layer when token configured.
    #[tokio::test]
    async fn ws_upgrade_rejects_without_token() {
        let app = test_router(test_state(Some("secret")));
        let res = app.oneshot(get_request("/ws")).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    #[test]
    fn sanitize_name_rejects_path_traversal() {
        assert!(sanitize_name("..").is_err());
        assert!(sanitize_name(".").is_err());
        assert!(sanitize_name("../board").is_err());
        assert!(sanitize_name("board/child").is_err());
        assert!(sanitize_name(".hidden").is_err());
        assert!(sanitize_name("trailing.").is_err());
        assert_eq!(sanitize_name("main").unwrap(), "main");
        assert_eq!(sanitize_name("my-board_v1").unwrap(), "my-board_v1");
    }

    #[test]
    fn ping_payload_exposes_only_liveness_fields() {
        // No board, config, or filesystem data may appear on the public route.
        let value = serde_json::to_value(ping_payload(Instant::now(), Utc::now())).unwrap();
        let mut keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(keys, ["status", "timestamp", "uptime_seconds", "version"]);
        assert_eq!(value["status"], "ok");
    }

    #[test]
    fn sanitize_accepts_safe_names() {
        assert!(sanitize_name("dev").is_ok());
        assert!(sanitize_name("my-board_2").is_ok());
        assert!(sanitize_name("a.b-c").is_ok());
        assert!(sanitize_name(&"x".repeat(64)).is_ok());
    }

    #[test]
    fn sanitize_rejects_traversal() {
        assert!(sanitize_name("").is_err());
        assert!(sanitize_name("../etc/passwd").is_err());
        assert!(sanitize_name("../../x").is_err());
        assert!(sanitize_name("/etc/passwd").is_err());
        assert!(sanitize_name("a/b").is_err());
        assert!(sanitize_name("a\\b").is_err());
        assert!(sanitize_name("x\0y").is_err());
        assert!(sanitize_name(&"x".repeat(65)).is_err());
        assert!(sanitize_name("dev board").is_err());
        assert!(sanitize_name("dev:board").is_err());
    }

    #[test]
    fn const_eq_compares_securely() {
        assert!(const_eq("abc", "abc"));
        assert!(!const_eq("abc", "abd"));
        assert!(!const_eq("abc", "ab"));
        assert!(!const_eq("", "a"));
        assert!(const_eq("", ""));
    }

    #[test]
    fn percent_decode_handles_encoded() {
        assert_eq!(percent_decode("hello"), "hello");
        assert_eq!(percent_decode("a%20b"), "a b");
        assert_eq!(percent_decode("%2Fetc%2Fpasswd"), "/etc/passwd");
        assert_eq!(percent_decode("100%25"), "100%");
        assert_eq!(percent_decode("bad%zz"), "bad%zz");
        assert_eq!(percent_decode("+"), "+");
    }

    #[test]
    fn route_scope_classifies_sensitive_surfaces() {
        assert_eq!(route_scope("GET", "/api/ping"), AuthScope::Public);
        assert_eq!(route_scope("GET", "/api/board"), AuthScope::Read);
        assert_eq!(route_scope("GET", "/api/repo/file"), AuthScope::Read);
        assert_eq!(route_scope("POST", "/api/exec"), AuthScope::Exec);
        assert_eq!(route_scope("POST", "/api/git/push"), AuthScope::Exec);
        assert_eq!(route_scope("POST", "/api/runs/abc/merge"), AuthScope::Maintain);
        assert_eq!(route_scope("POST", "/api/runs/abc/stop"), AuthScope::Operate);
        assert_eq!(route_scope("POST", "/api/board"), AuthScope::Maintain);
    }

    // ── Trust layer routes (SPEC-007) ──

    static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static TEMP_PROJECT_SEQ: AtomicU64 = AtomicU64::new(0);

    /// A throwaway board project for the duration of one test. Restores the
    /// process working directory on drop, before removing the directory.
    struct TempProject {
        dir: std::path::PathBuf,
        prev: std::path::PathBuf,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl TempProject {
        fn root(&self) -> &std::path::Path {
            &self.dir
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = std::env::set_current_dir(&self.prev);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn with_temp_project() -> TempProject {
        let lock = CWD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dir = std::env::temp_dir().join(format!(
            "bark_server_trust_{}_{}_{}",
            std::process::id(),
            TEMP_PROJECT_SEQ.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join(".board")).unwrap();
        std::fs::write(dir.join(".board").join("config.json"), r#"{"version":1}"#).unwrap();
        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(&dir)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {args:?} failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        git(&["init", "-q"]);
        git(&["config", "user.email", "test@example.com"]);
        git(&["config", "user.name", "Test"]);
        std::fs::write(dir.join("README.md"), "temp\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);

        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(&dir).unwrap();
        TempProject {
            dir,
            prev,
            _lock: lock,
        }
    }

    fn trust_router(state: Arc<AppState>) -> Router {
        Router::new()
            .route("/api/receipts", get(list_receipts_handler))
            .route("/api/receipts/{id}", get(get_receipt_handler))
            .route("/api/receipts/{id}/verify", post(verify_receipt_handler))
            .route("/api/guard/scan", post(guard_scan_handler))
            .route("/api/review/queue", get(review_queue_handler))
            .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
            .with_state(state)
    }

    fn post_json_request(uri: &str, body: serde_json::Value) -> Request {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    }

    fn put_json_request(uri: &str, body: serde_json::Value) -> Request {
        Request::builder()
            .method("PUT")
            .uri(uri)
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.to_string()))
            .unwrap()
    }

    async fn json_body(res: Response) -> serde_json::Value {
        let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn receipts_route_is_registered() {
        let _project = with_temp_project();
        let app = trust_router(test_state(None));
        let res = app.oneshot(get_request("/api/receipts")).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["receipts"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn receipt_routes_require_auth() {
        for (method, uri) in [
            ("GET", "/api/receipts"),
            ("GET", "/api/receipts/rcpt_deadbeef0000"),
            ("POST", "/api/receipts/rcpt_deadbeef0000/verify"),
            ("POST", "/api/guard/scan"),
            ("GET", "/api/review/queue"),
        ] {
            let app = trust_router(test_state(Some("secret")));
            let request = if method == "POST" {
                post_json_request(uri, serde_json::json!({}))
            } else {
                get_request(uri)
            };
            let res = app.oneshot(request).await.unwrap();
            assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{uri} leaked");
        }
    }

    #[tokio::test]
    async fn guard_scan_rejects_both_range_and_staged() {
        let _project = with_temp_project();
        let app = trust_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/guard/scan",
                serde_json::json!({ "range": "main...HEAD", "staged": true }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let value = json_body(res).await;
        assert!(value["error"].as_str().unwrap().contains("either"));
    }

    #[tokio::test]
    async fn guard_scan_returns_a_report() {
        let project = with_temp_project();
        std::fs::write(project.root().join("src.rs"), "fn main() {}\n").unwrap();
        let app = trust_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/guard/scan",
                serde_json::json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["version"], 1);
        assert!(value["findings"].is_array());
    }

    #[tokio::test]
    async fn review_queue_returns_json_array() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("work.board"),
            r#"title: work
columns:
- id: todo
  name: Todo
- id: review
  name: Review
cards:
- id: card-1
  title: Ship the trust layer
  column: review
"#,
        )
        .unwrap();
        let app = trust_router(test_state(None));
        let res = app
            .oneshot(get_request("/api/review/queue?board=work"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        let items = value["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["card_id"], "card-1");
        assert_eq!(items[0]["column"], "review");
    }

    fn project_router(state: Arc<AppState>) -> Router {
        Router::new()
            .route("/api/project", get(project_handler))
            .route("/api/projects", get(projects_handler))
            .route("/api/project/onboard", post(onboard_project_handler))
            .route("/api/project/init-git", post(init_git_handler))
            .route("/api/hooks", get(hooks_status_handler))
            .route("/api/hooks/install", post(install_hooks_handler))
            .route("/api/providers/{id}/models", get(provider_models_handler))
            .route("/api/models/sync-status", get(model_sync_status_handler))
            .route("/api/models/sync", post(model_sync_handler))
            .route("/api/models/custom", post(model_custom_handler))
            .route("/api/models/settings", put(model_settings_handler))
            .route("/api/threads/{id}/chat", post(chat_thread_handler))
            .route("/api/threads/{id}/chat/stop", post(stop_chat_handler))
            .route("/api/threads", post(create_thread_handler))
            .route("/api/exec", post(exec_handler))
        .route("/api/rules", get(list_rules_handler).post(add_rule_handler))
        .route("/api/rules/{title}", delete(delete_rule_handler))
        .route(
            "/api/schedules",
            get(list_schedules_handler).post(add_schedule_handler),
        )
        .route("/api/schedules/{id}", delete(delete_schedule_handler))
        .route("/api/schedules-run-due", post(run_schedules_handler))
            .route(
                "/api/contributions",
                get(contributions_handler).post(create_contribution_handler),
            )
            .route("/api/contributions/duplicates", get(contribution_duplicates_handler))
            .route("/api/runs/{id}/ancestry", get(run_ancestry_handler))
            .route("/api/runs/{id}/link", post(link_run_handler))
            .route("/api/runs/{id}/verify", post(verify_run_handler))
            .route("/api/usage", get(usage_handler))
            .with_state(state)
    }

    #[tokio::test]
    async fn project_snapshot_reports_the_real_temp_root() {
        let project = with_temp_project();
        let app = project_router(test_state(None));
        let res = app.oneshot(get_request("/api/project")).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(
            std::fs::canonicalize(value["root"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(project.root()).unwrap()
        );
        assert_eq!(value["is_git"], true);
        assert!(value["setup"]["board"].is_boolean());
        assert!(value["counts"]["cards"].is_number());
    }

    #[tokio::test]
    async fn onboarding_is_deterministic_and_idempotent() {
        let project = with_temp_project();
        let app = project_router(test_state(None));

        let first = app
            .clone()
            .oneshot(post_json_request("/api/project/onboard", serde_json::json!({})))
            .await
            .unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        let first = json_body(first).await;
        assert_eq!(first["ok"], true);
        let steps = first["steps"].as_array().unwrap();
        for id in ["board", "context", "team", "hooks", "providers"] {
            assert!(
                steps.iter().any(|step| step["id"] == id),
                "missing setup step {id}"
            );
        }
        assert!(project.root().join("project_context.md").exists());
        assert!(!first["project"]["boards"].as_array().unwrap().is_empty());

        let boards_after_first = first["project"]["boards"].as_array().unwrap().len();
        let agents_after_first = first["project"]["counts"]["agents"].as_u64().unwrap();

        let second = app
            .oneshot(post_json_request("/api/project/onboard", serde_json::json!({})))
            .await
            .unwrap();
        assert_eq!(second.status(), StatusCode::OK);
        let second = json_body(second).await;
        assert_eq!(
            second["project"]["boards"].as_array().unwrap().len(),
            boards_after_first
        );
        assert_eq!(
            second["project"]["counts"]["agents"].as_u64().unwrap(),
            agents_after_first
        );
        assert_eq!(second["project"]["setup"]["complete"], true);
    }

    #[tokio::test]
    async fn hooks_endpoints_install_and_report_real_files() {
        let project = with_temp_project();
        let app = project_router(test_state(None));
        let before = app
            .clone()
            .oneshot(get_request("/api/hooks"))
            .await
            .unwrap();
        assert_eq!(before.status(), StatusCode::OK);
        let before = json_body(before).await;
        assert_eq!(before["opencode"], false);

        let installed = app
            .clone()
            .oneshot(post_json_request(
                "/api/hooks/install",
                serde_json::json!({ "agents": ["opencode", "claude-code"] }),
            ))
            .await
            .unwrap();
        assert_eq!(installed.status(), StatusCode::OK);

        let after = app
            .oneshot(get_request("/api/hooks"))
            .await
            .unwrap();
        assert_eq!(after.status(), StatusCode::OK);
        let after = json_body(after).await;
        assert_eq!(after["opencode"], true);
        assert_eq!(after["claude_code"], true);
        assert!(project.root().join(".opencode/plugins/barkcli.ts").exists());
        assert!(project.root().join(".claude/settings.json").exists());
    }

    #[tokio::test]
    async fn provider_model_endpoint_rejects_unknown_providers() {
        let app = project_router(test_state(None));
        let res = app
            .oneshot(get_request("/api/providers/not-a-provider/models"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let value = json_body(res).await;
        assert!(value["error"].as_str().unwrap().contains("unknown provider"));
    }

    #[tokio::test]
    async fn model_sync_endpoints_work() {
        let app = project_router(test_state(None));

        // 1. Status endpoint
        let res = app
            .clone()
            .oneshot(get_request("/api/models/sync-status"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["success"], true);
        assert!(value["totalModels"].as_u64().unwrap() > 0);
        assert!(value["providers"].is_array());

        // 2. Add custom model
        let res = app
            .clone()
            .oneshot(post_json_request(
                "/api/models/custom",
                serde_json::json!({
                    "provider": "claude-code",
                    "model": "claude-test-model-frontier",
                    "action": "add"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["ok"], true);
        let models = value["models"].as_array().unwrap();
        assert!(models.iter().any(|m| m == "claude-test-model-frontier"));

        // 3. Remove custom model
        let res = app
            .clone()
            .oneshot(post_json_request(
                "/api/models/custom",
                serde_json::json!({
                    "provider": "claude-code",
                    "model": "claude-test-model-frontier",
                    "action": "remove"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        // 4. Update auto_sync setting
        let res = app
            .oneshot(put_json_request(
                "/api/models/settings",
                serde_json::json!({ "auto_sync": true }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn project_snapshot_discovers_real_commands() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("package.json"),
            r#"{"scripts":{"test":"vitest","build":"vite build"}}"#,
        )
        .unwrap();
        let app = project_router(test_state(None));
        let res = app.oneshot(get_request("/api/project")).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        let commands = value["commands"].as_array().unwrap();
        assert!(commands
            .iter()
            .any(|item| item["command"] == "npm run test"));
        assert!(commands
            .iter()
            .any(|item| item["command"] == "git status --short"));
    }

    #[tokio::test]
    async fn exec_endpoint_runs_in_the_project_root() {
        let project = with_temp_project();
        let app = project_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/exec",
                serde_json::json!({ "command": "printf bark && pwd" }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["ok"], true);
        assert_eq!(value["exit_code"], 0);
        assert!(value["stdout"].as_str().unwrap().contains("bark"));
        assert_eq!(
            std::fs::canonicalize(value["cwd"].as_str().unwrap()).unwrap(),
            std::fs::canonicalize(project.root()).unwrap()
        );
    }

    #[tokio::test]
    async fn chat_rejects_unknown_providers_before_starting_a_process() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("work.board"),
            "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
        )
        .unwrap();
        let app = project_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/threads/any-card/chat",
                serde_json::json!({ "text": "hello", "provider": "not-a-provider" }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let value = json_body(res).await;
        assert!(value["error"].as_str().unwrap().contains("unknown provider"));
    }

    #[tokio::test]
    async fn conversation_and_direct_build_threads_do_not_auto_propose_a_plan() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("work.board"),
            "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
        )
        .unwrap();
        let app = project_router(test_state(None));
        for mode in ["chat", "build"] {
        let res = app.clone()
            .oneshot(post_json_request(
                "/api/threads",
                serde_json::json!({
                    "text": "Where is the auth middleware?",
                    "backend": "opencode",
                    "mode": mode
                }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        let thread_id = value["thread_id"].as_str().unwrap();
        let events = barkcli_core::threads::read_events(thread_id).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, barkcli_core::threads::ThreadEventKind::User);
        }
    }

    #[tokio::test]
    async fn thread_actions_resolve_cards_in_other_boards_of_the_same_project() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("main.board"),
            "title: main\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
        )
        .unwrap();
        std::fs::write(
            project.root().join("tasks.board"),
            "title: tasks\ncolumns:\n- id: todo\n  name: Todo\ncards:\n- id: add-login-feature\n  title: Add login feature\n  column: todo\n",
        )
        .unwrap();

        // The navigator renders global rows while the currently-open board is
        // `main`; the card actually lives in `tasks`. Mutations must locate it
        // instead of returning a spurious "thread not found".
        let app = Router::new()
            .route(
                "/api/threads/{id}",
                axum::routing::patch(update_thread_handler).delete(delete_thread_handler),
            )
            .with_state(test_state(None));

        let res = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/threads/add-login-feature?name=main")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "delete should resolve the card's real board");
        let board =
            barkcli_core::storage::board_file::read_board_at(project.root(), "tasks").unwrap();
        assert!(!board.cards.iter().any(|c| c.id == "add-login-feature"));
    }

    #[tokio::test]
    async fn contributions_link_and_ancestry_are_real() {
        let _project = with_temp_project();
        let store = barkcli_core::runtime::RuntimeStore::from_project().unwrap();
        let make = |id: &str, author: &str| {
            let mut start = sm_test_start(id);
            start.agent_id = Some(author.into());
            store.create_run(&start).unwrap();
        };
        make("run_root", "agent-a");
        make("run_child", "agent-b");
        let app = project_router(test_state(None));
        let res = app
            .clone()
            .oneshot(post_json_request(
                "/api/runs/run_child/link",
                serde_json::json!({ "parent_id": "run_root" }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);

        let res = app
            .oneshot(get_request("/api/runs/run_child/ancestry"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["lineage"].as_array().unwrap().len(), 2);
        let contributions = project_router(test_state(None))
            .oneshot(get_request("/api/contributions"))
            .await
            .unwrap();
        assert_eq!(contributions.status(), StatusCode::OK);
        let value = json_body(contributions).await;
        assert_eq!(value["metrics"]["total_nodes"], 2);
        assert_eq!(value["metrics"]["edges"], 1);
    }

    #[tokio::test]
    async fn manual_contributions_are_created_and_indexed() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("work.board"),
            "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
        )
        .unwrap();
        let app = project_router(test_state(None));
        let res = app
            .clone()
            .oneshot(post_json_request(
                "/api/contributions",
                serde_json::json!({
                    "title": "A manual insight",
                    "kind": "hypothesis",
                    "text": "The cache is cold"
                }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert_eq!(value["kind"], "hypothesis");
        assert!(value["id"].as_str().unwrap().starts_with("run_"));

        let res = app.oneshot(get_request("/api/contributions")).await.unwrap();
        let value = json_body(res).await;
        assert_eq!(value["metrics"]["total_nodes"], 1);
        assert_eq!(value["open_hypotheses"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn self_verification_is_rejected_by_the_http_layer() {
        let project = with_temp_project();
        std::fs::write(
            project.root().join("work.board"),
            "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
        )
        .unwrap();
        let store = barkcli_core::runtime::RuntimeStore::from_project().unwrap();
        let start = sm_test_start("run_self");
        let mut run = store.create_run(&start).unwrap();
        run.status = barkcli_core::runtime::RunStatus::Passed;
        store.save_run(&run).unwrap();
        let app = project_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/runs/run_self/verify",
                serde_json::json!({ "verifier": "builder-1" }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let value = json_body(res).await;
        assert!(value["error"]
            .as_str()
            .unwrap()
            .contains("self-verification"));
    }

    fn sm_test_start(id: &str) -> barkcli_core::runtime::StartRun {
        barkcli_core::runtime::StartRun {
            run_id: id.into(),
            thread_id: "card-1".into(),
            card_id: "card-1".into(),
            prompt: String::new(),
            cwd: std::env::current_dir().unwrap().to_string_lossy().to_string(),
            provider: "fake".into(),
            model: None,
            role: Some("builder".into()),
            agent_id: Some("builder-1".into()),
            permission_mode: "auto".into(),
            provider_session_id: None,
            raw_log_path: None,
        }
    }

    #[tokio::test]
    async fn stopping_an_idle_chat_is_an_explicit_error() {
        let app = project_router(test_state(None));
        let res = app
            .oneshot(post_json_request(
                "/api/threads/any-card/chat/stop",
                serde_json::json!({}),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST);
        let value = json_body(res).await;
        assert!(value["error"].as_str().unwrap().contains("no active chat"));
    }

    #[tokio::test]
    async fn usage_endpoint_reports_token_consumption_and_limits() {
        let _project = with_temp_project();
        let app = project_router(test_state(None));
        let res = app
            .oneshot(get_request("/api/usage"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let value = json_body(res).await;
        assert!(value["summary"].is_object());
        assert!(value["summary"]["total_tokens"].is_number());
        assert!(value["summary"]["cache_hit_rate"].is_number());
        assert!(value["summary"]["total_cost_usd"].is_number());
        assert!(value["models"].is_array());
        assert!(value["providers"].is_array());
        assert!(value["daily"].is_array());
        assert!(value["limits"].is_array());
    }
}
