//! `orchestration` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

pub(crate) async fn list_trains_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let trains = barkcli_core::runtime::merge_train::list_trains().map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "trains": trains })))
}

#[derive(Deserialize)]
pub(crate) struct PlanTrainRequest {
    board: Option<String>,
    run_ids: Option<Vec<String>>,
}

pub(crate) async fn plan_train_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PlanTrainRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let _ = &state;
    let train = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        let store = barkcli_core::runtime::RuntimeStore::from_project()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let mut runs = store
            .list_runs(None)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        if let Some(ids) = req.run_ids {
            runs.retain(|r| ids.contains(&r.id));
        } else {
            runs.retain(|r| r.gate.as_ref().map(|g| g.verified()).unwrap_or(false));
        }
        let root = barkcli_core::runtime::merge_train::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let train = barkcli_core::runtime::merge_train::plan_train(&runs, None, &root)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        barkcli_core::runtime::merge_train::save_train(&train)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        Ok(serde_json::to_value(&train).unwrap_or(serde_json::json!({})))
    })
    .await
    .map_err(|e| ServerError::internal(format!("plan train task failed: {e}")))??;
    Ok(Json(train))
}

pub(crate) async fn get_train_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let train = barkcli_core::runtime::merge_train::load_train(&id).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(&train).unwrap_or(serde_json::json!({}))))
}

pub(crate) async fn run_train_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let result = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        let train = barkcli_core::runtime::merge_train::load_train(&id)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let service = barkcli_core::runtime::RunService::from_project(&board_name)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let result = barkcli_core::runtime::merge_train::execute_train(train, |item| {
            service.merge(&item.run_id, true)?;
            Ok(())
        })
        .map_err(|e| ServerError::internal(e.to_string()))?;
        Ok(serde_json::to_value(&result).unwrap_or(serde_json::json!({})))
    })
    .await
    .map_err(|e| ServerError::internal(format!("run train task failed: {e}")))??;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(result))
}

#[derive(Deserialize)]
pub(crate) struct GateCheckRequest {
    path: Option<String>,
    command: Option<String>,
}

pub(crate) async fn gate_check_handler(
    Json(req): Json<GateCheckRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let verdict = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        let root = project_root_or_cwd();
        let path = match req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(candidate) => barkcli_core::repo::validate_workspace_dir(&root, candidate)
                .map_err(|e| ServerError::bad(e.to_string()))?,
            None => std::fs::canonicalize(&root).unwrap_or(root),
        };
        let verdict = barkcli_core::agent::gate::check_worktree(&path, req.command.as_deref())
            .map_err(|e| ServerError::internal(e.to_string()))?;
        Ok(serde_json::to_value(&verdict).unwrap_or(serde_json::json!({})))
    })
    .await
    .map_err(|e| ServerError::internal(format!("gate check task failed: {e}")))??;
    Ok(Json(verdict))
}

pub(crate) async fn worktrees_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let rows = tokio::task::spawn_blocking(barkcli_core::agent::worktree::lifecycle::list_with_health)
        .await
        .map_err(|e| ServerError::internal(format!("worktrees task failed: {e}")))?
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "worktrees": rows })))
}

/// Inventory every agent worktree with size on disk, merge state, age, and
/// whether a run still owns it. Walking checkouts is slow, so it runs off the
/// async runtime.
pub(crate) async fn worktree_inventory_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let inventory = tokio::task::spawn_blocking(barkcli_core::agent::worktree::cleanup::inventory)
        .await
        .map_err(|error| ServerError::internal(error.to_string()))?
        .map_err(|error| ServerError::internal(error.to_string()))?;
    Ok(Json(
        serde_json::to_value(inventory).unwrap_or_else(|_| serde_json::json!({})),
    ))
}

#[derive(Deserialize)]
pub(crate) struct WorktreeCleanupRequest {
    /// Explicit slugs. Nothing is removed implicitly: the client has to name
    /// what the person confirmed.
    #[serde(default)]
    slugs: Vec<String>,
    /// Report what would happen without deleting anything.
    #[serde(default)]
    dry_run: bool,
}

/// Remove selected worktrees after re-checking each one is still safe.
/// Active runs, uncommitted changes, and unmerged work are refused per slug.
pub(crate) async fn worktree_cleanup_handler(
    Json(req): Json<WorktreeCleanupRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.slugs.is_empty() {
        return Err(ServerError::bad("select at least one worktree to clean up"));
    }
    let result = tokio::task::spawn_blocking(move || {
        barkcli_core::agent::worktree::cleanup::cleanup(&req.slugs, req.dry_run)
    })
    .await
    .map_err(|error| ServerError::internal(error.to_string()))?
    .map_err(|error| ServerError::internal(error.to_string()))?;
    Ok(Json(
        serde_json::to_value(result).unwrap_or_else(|_| serde_json::json!({})),
    ))
}

#[derive(Deserialize)]
pub(crate) struct CheckpointRequest {
    label: Option<String>,
}

pub(crate) async fn worktree_checkpoint_handler(
    Path(slug): Path<String>,
    Json(req): Json<CheckpointRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let label = req.label.as_deref().unwrap_or("auto");
    let r#ref = barkcli_core::agent::worktree::lifecycle::checkpoint(&slug, label).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "ok": true, "ref": r#ref })))
}

// ── Orchestration Handlers ──

#[derive(serde::Serialize)]
pub(crate) struct OrchestrateNextResponse {
    task: Option<TaskRequest>,
    insights: Vec<String>,
}

pub(crate) async fn orchestrate_next_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<OrchestrateNextResponse>, ServerError> {
    let board_name = resolve_board_name(&state, None)?;
    let tasks_path = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("tasks")
        .join(format!("{}.json", board_name));

    let queue = if tasks_path.exists() {
        TaskQueue::load(&tasks_path).map_err(|e| ServerError::internal(e.to_string()))?
    } else {
        TaskQueue::new()
    };

    let task = queue.next_pending().cloned();
    let mut insights = Vec::new();

    if task.is_none() {
        insights.push("No pending tasks available".to_string());
    }

    Ok(Json(OrchestrateNextResponse { task, insights }))
}

#[derive(serde::Serialize)]
pub(crate) struct OrchestrateCycleResponse {
    cycle_number: usize,
    tasks_created: usize,
    tasks_dispatched: usize,
    tasks_completed: usize,
    tasks_failed: usize,
    insights: Vec<String>,
}

pub(crate) async fn orchestrate_cycle_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<OrchestrateCycleResponse>, ServerError> {
    let board_name = resolve_board_name(&state, None)?;

    // Load board
    let board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    // Create orchestration engine
    let mut engine = barkcli_core::agent::orchestrate::OrchestrationEngine::new(
        &board_name,
        barkcli_core::agent::roles::AgentRole::ScrumMaster,
        board,
    )
    .map_err(|e| ServerError::internal(e.to_string()))?;

    // Run cycle
    let result = engine
        .run_cycle()
        .map_err(|e| ServerError::internal(e.to_string()))?;

    Ok(Json(OrchestrateCycleResponse {
        cycle_number: result.cycle_number,
        tasks_created: result.tasks_created,
        tasks_dispatched: result.tasks_dispatched,
        tasks_completed: result.tasks_completed,
        tasks_failed: result.tasks_failed,
        insights: result.insights,
    }))
}

#[derive(serde::Serialize)]
pub(crate) struct OrchestrateStatusResponse {
    status: String,
    cycle_count: usize,
    tasks_dispatched: usize,
    tasks_completed: usize,
    tasks_failed: usize,
}

pub(crate) async fn orchestrate_status_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<OrchestrateStatusResponse>, ServerError> {
    let board_name = resolve_board_name(&state, None)?;

    let status =
        barkcli_core::agent::orchestrate::OrchestrationEngine::load_state(&board_name)
            .map_err(|e| ServerError::internal(e.to_string()))?;

    match status {
        Some(state) => Ok(Json(OrchestrateStatusResponse {
            status: state.status.display_name().to_string(),
            cycle_count: state.cycle_count,
            tasks_dispatched: state.tasks_dispatched,
            tasks_completed: state.tasks_completed,
            tasks_failed: state.tasks_failed,
        })),
        None => Ok(Json(OrchestrateStatusResponse {
            status: "Not started".to_string(),
            cycle_count: 0,
            tasks_dispatched: 0,
            tasks_completed: 0,
            tasks_failed: 0,
        })),
    }
}

#[derive(Deserialize)]
pub(crate) struct CreateContributionRequest {
    title: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default)]
    author: Option<String>,
    #[serde(default)]
    files: Vec<String>,
}

pub(crate) async fn create_contribution_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateContributionRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ServerError::bad("title is required"));
    }
    let kind = barkcli_core::runtime::event::ContributionKind::parse(
        req.kind.as_deref().unwrap_or("insight"),
    );
    let author = req
        .author
        .clone()
        .or_else(|| std::env::var("USER").ok())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "human".into());
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = barkcli_core::commands::contribute::manual_contribution(
        &store,
        &title,
        kind,
        &author,
        req.parent.as_deref(),
        req.files.clone(),
        req.text.as_deref(),
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;
    broadcast_contribution(&state.tx, "contribution_published", &run.id);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(run).unwrap_or(serde_json::json!(null))))
}

pub(crate) async fn contributions_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let analysis = store
        .contribution_index()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .analysis();
    Ok(Json(
        serde_json::to_value(analysis).unwrap_or(serde_json::json!({})),
    ))
}

pub(crate) async fn contribution_duplicates_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let index = store
        .contribution_index()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let duplicates = index
        .duplicate_candidates()
        .into_iter()
        .map(|candidate| {
            serde_json::json!({
                "left": candidate.left,
                "right": candidate.right,
                "shared_files": candidate.shared_files,
            })
        })
        .collect::<Vec<_>>();
    Ok(Json(serde_json::json!({ "duplicates": duplicates })))
}

#[derive(Deserialize, Default)]
pub(crate) struct GuardScanRequest {
    /// Git revision range, e.g. `main...HEAD`.
    #[serde(default)]
    range: Option<String>,
    /// Scan only staged changes.
    #[serde(default)]
    staged: bool,
    /// Scan a branch against the repository base branch.
    #[serde(default)]
    branch: Option<String>,
}

pub(crate) async fn guard_scan_handler(
    Json(req): Json<GuardScanRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.range.is_some() && req.staged {
        return Err(ServerError::bad("use either `range` or `staged`, not both"));
    }
    if req.branch.is_some() && (req.range.is_some() || req.staged) {
        return Err(ServerError::bad(
            "use either `branch` or `range`/`staged`, not both",
        ));
    }

    let report = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        let root = barkcli_core::storage::board_dir::find_project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let settings = barkcli_core::storage::board_dir::find_board_dir_opt()
            .ok()
            .flatten()
            .and_then(|dir| barkcli_core::storage::config_store::read_config(&dir).ok())
            .map(|config| config.guard)
            .unwrap_or_default();
        if !settings.enabled {
            return Err(ServerError::bad(
                "guard is disabled (`guard.enabled = false` in .board/config.json)",
            ));
        }

        let scope = if let Some(branch) = req.branch.as_deref() {
            barkcli_core::guard::branch_scope(&root, branch)
                .map_err(|e| ServerError::bad(e.to_string()))?
        } else if let Some(range) = req.range {
            barkcli_core::guard::diff::DiffScope::Range(range)
        } else if req.staged {
            barkcli_core::guard::diff::DiffScope::Staged
        } else {
            barkcli_core::guard::diff::DiffScope::Worktree
        };
        let options = barkcli_core::guard::GuardOptions::from_settings(scope, &settings);
        let report = barkcli_core::guard::scan(&root, &options)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        serde_json::to_value(report).map_err(|e| ServerError::internal(e.to_string()))
    })
    .await
    .map_err(|e| ServerError::internal(format!("guard scan task failed: {e}")))??;

    Ok(Json(report))
}

#[derive(Deserialize)]
pub(crate) struct OrchestraQuery {
    name: Option<String>,
    #[serde(default)]
    auto_dispatch: bool,
}

pub(crate) async fn orchestra_snapshot_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<OrchestraQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snapshot = service
        .snapshot(params.auto_dispatch)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(snapshot).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize, Default)]
pub(crate) struct OrchestraTickRequest {
    #[serde(default = "default_true")]
    auto_dispatch: bool,
}

pub(crate) fn default_true() -> bool {
    true
}

pub(crate) async fn orchestra_tick_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<OrchestraTickRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snapshot = service
        .snapshot(req.auto_dispatch)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    if req.auto_dispatch {
        let _ = state.tx.send("reload".to_string());
    }
    Ok(Json(
        serde_json::to_value(snapshot).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct CreateOrchestraPlanRequest {
    #[serde(default)]
    card_id: Option<String>,
    #[serde(default)]
    plan: Option<barkcli_core::agent::ProductPlan>,
}

pub(crate) async fn create_orchestra_plan_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<CreateOrchestraPlanRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = if let Some(mut plan) = req.plan {
        if plan.parent_card_id.trim().is_empty() {
            if let Some(card_id) = req.card_id {
                plan.parent_card_id = card_id;
            }
        }
        service
            .create_plan_from(plan)
            .map_err(|e| ServerError::bad(e.to_string()))?
    } else {
        let card_id = req
            .card_id
            .ok_or_else(|| ServerError::bad("card_id or plan is required"))?;
        service
            .create_plan(&card_id)
            .map_err(|e| ServerError::bad(e.to_string()))?
    };
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn get_orchestra_plan_handler(
    State(state): State<Arc<AppState>>,
    Path(plan_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .reconcile_plan(&plan_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn approve_orchestra_plan_handler(
    State(state): State<Arc<AppState>>,
    Path(plan_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .approve_plan(&plan_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn dispatch_orchestra_plan_handler(
    State(state): State<Arc<AppState>>,
    Path(plan_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let tx = state.thread_tx.clone();
    let sink: barkcli_core::runtime::ThreadSink = Arc::new(move |event| {
        let _ = tx.send(event);
    });
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let report = service
        .dispatch_plan(&plan_id, Some(sink))
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(report).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn cancel_orchestra_plan_handler(
    State(state): State<Arc<AppState>>,
    Path(plan_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .cancel_plan(&plan_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct AssignOrchestraTaskRequest {
    agent_id: String,
}

pub(crate) async fn assign_orchestra_task_handler(
    State(state): State<Arc<AppState>>,
    Path((plan_id, task_id)): Path<(String, String)>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<AssignOrchestraTaskRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .assign_task(&plan_id, &task_id, &req.agent_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn orchestra_task_assignments_handler(
    State(state): State<Arc<AppState>>,
    Path((plan_id, task_id)): Path<(String, String)>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let ranked = service
        .assignments(&plan_id, &task_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({ "recommendations": ranked })))
}

pub(crate) async fn retry_orchestra_task_handler(
    State(state): State<Arc<AppState>>,
    Path((plan_id, task_id)): Path<(String, String)>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .retry_task(&plan_id, &task_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let report = service
        .dispatch_plan(&plan_id, None)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "plan": plan, "report": report })))
}

#[derive(Deserialize)]
pub(crate) struct AnswerQuestionRequest {
    answer: String,
}

pub(crate) async fn answer_orchestra_question_handler(
    State(state): State<Arc<AppState>>,
    Path((plan_id, question_id)): Path<(String, String)>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<AnswerQuestionRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let plan = service
        .answer_question(&plan_id, &question_id, &req.answer)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(plan).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}
