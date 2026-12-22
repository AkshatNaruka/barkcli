//! `runs` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(serde::Serialize)]
pub(crate) struct RunLiveResponse {
    sessions: Vec<barkcli_core::agent::LiveSession>,
}

/// Live snapshot of runner-owned sessions (the attempts `barkcli run` is
/// currently watching). Powers the web UI's live panel.
pub(crate) async fn run_live_handler() -> Result<Json<RunLiveResponse>, ServerError> {
    let sessions = barkcli_core::agent::live_sessions()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(RunLiveResponse { sessions }))
}

/// Locate the project root that owns `run_id`, searching the open project and
/// recently opened ones. Globally-listed threads can then inspect or answer
/// runs that belong to another checkout.
pub(crate) fn resolve_run_root(run_id: &str) -> Option<std::path::PathBuf> {
    let mut roots = vec![project_root_or_cwd()];
    for root in read_desktop_recent_project_roots() {
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    for root in roots {
        if let Ok(store) = barkcli_core::runtime::RuntimeStore::from_project_root(&root) {
            if store.load_run(run_id).is_ok() {
                return Some(root);
            }
        }
    }
    None
}

pub(crate) async fn get_run_handler(
    Path(run_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::util::path::validate_resource_id(&run_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let root = resolve_run_root(&run_id).unwrap_or_else(project_root_or_cwd);
    let run = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    Ok(Json(serde_json::to_value(run).unwrap_or(serde_json::json!(null))))
}

pub(crate) async fn run_ancestry_handler(
    Path(run_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let index = store
        .contribution_index()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let lineage = index.ancestry(&run_id);
    if lineage.is_empty() {
        return Err(ServerError::bad(format!("run not found: {run_id}")));
    }
    let descendants = index.descendants(&run_id);
    Ok(Json(serde_json::json!({
        "run_id": run_id,
        "lineage": lineage,
        "descendants": descendants,
    })))
}

#[derive(Deserialize)]
pub(crate) struct LinkRunRequest {
    parent_id: String,
}

pub(crate) async fn link_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Json(req): Json<LinkRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::util::path::validate_resource_id(&run_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    barkcli_core::util::path::validate_resource_id(&req.parent_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = store
        .link_run(&run_id, &req.parent_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(run).unwrap_or(serde_json::json!(null))))
}

#[derive(Deserialize)]
pub(crate) struct VerifyRunRequest {
    verifier: String,
    #[serde(default)]
    note: Option<String>,
}

pub(crate) async fn verify_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<VerifyRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let verifier = req.verifier.trim().to_string();
    if verifier.is_empty() {
        return Err(ServerError::bad("verifier is required"));
    }
    let note = req.note.clone();
    let run_id_for_task = run_id.clone();
    let board_for_task = board_name.clone();
    let run = tokio::task::spawn_blocking(move || {
        let service = barkcli_core::runtime::RunService::from_project(&board_for_task)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;
        service.verify(&run_id_for_task, &verifier, note)
    })
    .await
    .map_err(|e| ServerError::internal(format!("verification task failed: {e}")))?
    .map_err(|e| ServerError::bad(e.to_string()))?;
    // The store appended a Review event; forward it to connected threads so
    // the verification is visible without a refresh.
    if let Ok(events) = barkcli_core::threads::read_events(&run.card_id) {
        if let Some(event) = events.last() {
            let _ = state.thread_tx.send(event.clone());
        }
    }
    state.invalidate_review_queue_current_project();
    broadcast_contribution(&state.tx, "contribution_verified", &run.id);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "run": run,
    })))
}

pub(crate) async fn run_diff_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let root = resolve_run_root(&run_id).unwrap_or_else(project_root_or_cwd);
    let service = barkcli_core::runtime::RunService::from_project_root(&board_name, &root)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let diff = service
        .diff(&run_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::to_value(diff).unwrap_or(serde_json::json!(null))))
}

pub(crate) async fn run_gate_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let root = resolve_run_root(&run_id).unwrap_or_else(project_root_or_cwd);
    let service = barkcli_core::runtime::RunService::from_project_root(&board_name, &root)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = service
        .store()
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    let log = run
        .gate
        .as_ref()
        .and_then(|gate| gate.log_path.as_deref())
        .and_then(|path| std::fs::read_to_string(path).ok())
        .unwrap_or_default();
    let gate = run.gate.clone();
    let eligibility = service.merge_eligibility(&run);
    Ok(Json(serde_json::json!({
        "run": run,
        "gate": gate,
        "log": log,
        "eligibility": eligibility,
    })))
}

#[derive(Deserialize)]
pub(crate) struct CheckRunRequest {
    command: Option<String>,
}

pub(crate) async fn check_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<CheckRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board = resolve_board_name(&state, params.name)?;
    let command = req.command.clone();
    let run = tokio::task::spawn_blocking(move || {
        barkcli_core::runtime::RunService::from_project(&board)?.check(&run_id, command.as_deref())
    }).await.map_err(|error| ServerError::internal(error.to_string()))?
        .map_err(|error| ServerError::bad(error.to_string()))?;
    if let Ok(events) = barkcli_core::threads::read_events(&run.card_id) {
        if let Some(event) = events.last() { let _ = state.thread_tx.send(event.clone()); }
    }
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".into());
    Ok(Json(serde_json::to_value(run).unwrap_or_default()))
}

pub(crate) async fn run_context_handler(
    Path(run_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::context::ContextStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    let context = run
        .context_manifest_id
        .as_deref()
        .and_then(|manifest_id| store.load_pack(manifest_id).ok());
    Ok(Json(serde_json::json!({
        "run": run,
        "context": context,
        "available": context.is_some(),
    })))
}

pub(crate) async fn stop_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let service = barkcli_core::runtime::RunService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    // A stopped run inside an orchestra plan must stop its sibling tasks too.
    let cascaded = barkcli_core::agent::OrchestraService::from_project(&board_name)
        .ok()
        .and_then(|orchestra| orchestra.stop_run_cascade(&run_id).ok())
        .flatten();
    let run = if cascaded.is_some() {
        service
            .store()
            .load_run(&run_id)
            .map_err(|e| ServerError::bad(format!("run not found: {e}")))?
    } else {
        service
            .stop(&run_id)
            .map_err(|e| ServerError::bad(e.to_string()))?
    };
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(run).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

/// B4.2: optional SHA attestation binds approval/merge intent to the reviewed revision.
/// Backward compatible — omitted fields preserve legacy behavior (core still verifies proof/heads).
#[derive(serde::Deserialize, Default)]
pub(crate) struct MergeRunRequest {
    #[serde(default)]
    approved: bool,
    /// If provided, merge is rejected unless it matches the run's current/tested head.
    #[serde(default)]
    expected_head_sha: Option<String>,
}

pub(crate) async fn merge_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<MergeRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if !req.approved {
        return Err(ServerError::bad(
            "merge requires explicit human approval (approved: true)",
        ));
    }
    let board_name = resolve_board_name(&state, params.name)?;
    // B4.2: optional SHA attestation — reject stale client intent before merge.
    // Core merge still independently verifies proof/heads; this gives a clear early error.
    if let Some(expected) = req.expected_head_sha.as_deref().filter(|s| !s.trim().is_empty()) {
        let run = barkcli_core::runtime::RuntimeStore::from_project()
            .map_err(|e| ServerError::internal(e.to_string()))?
            .load_run(&run_id)
            .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
        let actual = run
            .gate
            .as_ref()
            .and_then(|g| g.verification.as_ref())
            .map(|v| v.tested_head.as_str())
            .or(run.head_sha.as_deref())
            .unwrap_or("");
        if actual != expected.trim() {
            return Err(ServerError::bad(format!(
                "stale approval/merge intent: expected head {}, run is at {}. Re-review and retry.",
                expected.trim(),
                actual
            )));
        }
    }
    let service = barkcli_core::runtime::RunService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let outcome = service
        .merge(&run_id, req.approved)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    broadcast_contribution(&state.tx, "contribution_merged", &run_id);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(outcome).unwrap_or(serde_json::json!(null))))
}

#[derive(Deserialize)]
pub(crate) struct RequestChangesRequest {
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

pub(crate) async fn request_changes_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<RequestChangesRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let store = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let previous = store
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    let review = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load(&run_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let digest = review.prompt_digest();
    if digest.trim().is_empty() && req.note.as_deref().unwrap_or("").trim().is_empty() {
        return Err(ServerError::bad(
            "add a review comment or a note before requesting changes",
        ));
    }
    let mut prompt = format!(
        "Address the human review feedback for this task. Keep the change scoped to the feedback.\n\n{}",
        if digest.trim().is_empty() {
            "General feedback:".to_string()
        } else {
            format!("Review comments:\n{digest}")
        }
    );
    if let Some(note) = req.note.filter(|note| !note.trim().is_empty()) {
        prompt.push_str(&format!("\nAdditional note:\n{note}\n"));
    }
    prompt.push_str("\nRun the project gate and commit the fix. Do not merge or push.");
    let tx = state.thread_tx.clone();
    let sink: barkcli_core::runtime::ThreadSink = Arc::new(move |event| {
        let _ = tx.send(event);
    });
    let service = barkcli_core::runtime::RunService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = service
        .start_for_card(
            &previous.card_id,
            barkcli_core::runtime::CreateRunRequest {
                provider: req.provider.or_else(|| Some(previous.provider.clone())),
                model: req.model.or_else(|| previous.model.clone()),
                role: previous.role.clone(),
                agent_id: previous.agent_id.clone(),
                permission_mode: Some("auto".into()),
                prompt: Some(prompt),
                test_cmd: previous.gate.as_ref().and_then(|gate| gate.command.clone()),
                skills: Vec::new(),
                resume: true,
                parent_run_id: Some(previous.id.clone()),
                contributes_to: Vec::new(),
                kind: None,
                author: None,
                skip_gate: false,
            },
            Some(sink),
        )
        .map_err(|e| ServerError::bad(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "run": run, "comments": review.open_comments().len() })))
}

#[derive(Deserialize)]
pub(crate) struct AskRunRequest {
    question: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    line: Option<u32>,
}

pub(crate) async fn ask_about_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<AskRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let question = req.question.trim();
    if question.is_empty() {
        return Err(ServerError::bad("a question is required"));
    }
    let board_name = resolve_board_name(&state, params.name)?;
    let previous = barkcli_core::runtime::RuntimeStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    let location = req
        .path
        .as_deref()
        .map(|path| match req.line {
            Some(line) => format!(" at {path}:{line}"),
            None => format!(" at {path}"),
        })
        .unwrap_or_default();
    let prompt = format!(
        "Answer this review question{location}. Do not modify files, run the gate, commit, or merge.\n\nQuestion: {question}"
    );
    let tx = state.thread_tx.clone();
    let sink: barkcli_core::runtime::ThreadSink = Arc::new(move |event| {
        let _ = tx.send(event);
    });
    let service = barkcli_core::runtime::RunService::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let run = service
        .start_for_card(
            &previous.card_id,
            barkcli_core::runtime::CreateRunRequest {
                provider: Some(previous.provider.clone()),
                model: previous.model.clone(),
                role: Some("reviewer".into()),
                agent_id: None,
                permission_mode: Some("read-only".into()),
                prompt: Some(prompt),
                test_cmd: None,
                skills: Vec::new(),
                resume: true,
                parent_run_id: Some(previous.id.clone()),
                contributes_to: Vec::new(),
                kind: None,
                author: None,
                skip_gate: true,
            },
            Some(sink),
        )
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "run": run })))
}

// ---------------------------------------------------------------------------
// Trust layer: receipts, guard, and the review queue (SPEC-007)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
pub(crate) struct ReceiptQuery {
    #[serde(default)]
    card_id: Option<String>,
}

pub(crate) async fn list_receipts_handler(
    Query(query): Query<ReceiptQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let receipts = barkcli_core::receipt::list_receipts(&root, query.card_id.as_deref())
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let summaries: Vec<barkcli_core::receipt::ReceiptSummary> =
        receipts.iter().map(Into::into).collect();
    Ok(Json(serde_json::json!({ "receipts": summaries })))
}

pub(crate) async fn get_receipt_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let receipt = barkcli_core::receipt::find_receipt(&root, &id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let markdown = barkcli_core::receipt::to_markdown(&receipt);
    Ok(Json(
        serde_json::json!({ "receipt": receipt, "markdown": markdown }),
    ))
}

#[derive(Deserialize, Default)]
pub(crate) struct VerifyReceiptRequest {
    #[serde(default)]
    rerun_gate: bool,
}

pub(crate) async fn verify_receipt_handler(
    Path(id): Path<String>,
    Json(req): Json<VerifyReceiptRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let verification = barkcli_core::receipt::verify_receipt(&root, &id, req.rerun_gate)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(verification)
            .map_err(|e| ServerError::internal(e.to_string()))?,
    ))
}

#[derive(Deserialize)]
pub(crate) struct ApproveRunRequest {
    approved: bool,
    #[serde(default)]
    note: Option<String>,
    #[serde(default)]
    merge: bool,
    /// B4.2: optional SHA attestation for stale-review prevention (backward compatible).
    #[serde(default)]
    expected_head_sha: Option<String>,
}

pub(crate) async fn approve_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<ApproveRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let root = resolve_run_root(&run_id).unwrap_or_else(project_root_or_cwd);
    let run = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    // B4.2: validate SHA attestation when provided (approval intent bound to reviewed revision).
    if let Some(expected) = req.expected_head_sha.as_deref().filter(|s| !s.trim().is_empty()) {
        let actual = run
            .gate
            .as_ref()
            .and_then(|g| g.verification.as_ref())
            .map(|v| v.tested_head.as_str())
            .or(run.head_sha.as_deref())
            .unwrap_or("");
        if actual != expected.trim() {
            return Err(ServerError::bad(format!(
                "stale approval intent: expected head {}, run is at {}. Re-review and retry.",
                expected.trim(),
                actual
            )));
        }
    }
    let event = barkcli_core::threads::ThreadEvent::new(
        &run.card_id,
        barkcli_core::threads::ThreadEventKind::ApprovalResolved,
        "you",
        if req.approved {
            "Approved merge".to_string()
        } else {
            "Rejected merge".to_string()
        },
        Some(serde_json::json!({
            "run_id": run.id,
            "approved": req.approved,
            "note": req.note,
            "kind": "merge",
            "expected_head_sha": req.expected_head_sha,
            "attested_head_sha": run.gate.as_ref().and_then(|g| g.verification.as_ref()).map(|v| v.tested_head.clone()).or(run.head_sha.clone()),
        })),
    );
    let _ = barkcli_core::threads::append_event_to_dir(
        &root.join(".board").join("threads"),
        &run.card_id,
        &event,
    );
    let _ = state.thread_tx.send(event);
    let mut outcome = None;
    if req.approved && req.merge {
        let service = barkcli_core::runtime::RunService::from_project_root(&board_name, &root)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        outcome = Some(
            service
                .merge(&run_id, true)
                .map_err(|e| ServerError::bad(e.to_string()))?,
        );
    }
    state.review_queue_cache.invalidate_project(&root);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "approved": req.approved,
        "merged": outcome.is_some(),
        "outcome": outcome,
    })))
}

#[derive(Deserialize)]
pub(crate) struct AnswerRunRequest {
    text: String,
}
pub(crate) async fn answer_run_handler(
    State(state): State<Arc<AppState>>,
    Path(run_id): Path<String>,
    Json(req): Json<AnswerRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = resolve_run_root(&run_id).unwrap_or_else(project_root_or_cwd);
    let run = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load_run(&run_id)
        .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
    let event = barkcli_core::threads::ThreadEvent::new(
        &run.card_id,
        barkcli_core::threads::ThreadEventKind::Answer,
        "you",
        &req.text,
        Some(serde_json::json!({ "run_id": run.id })),
    );
    let _ = barkcli_core::threads::append_event_to_dir(
        &root.join(".board").join("threads"),
        &run.card_id,
        &event,
    );
    let _ = state.thread_tx.send(event.clone());
    Ok(Json(
        serde_json::to_value(event).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct RunSteerRequest {
    pub(crate) guidance: String,
}

/// Steer a running run through its provider's live input (Claude Code
/// stream-json stdin). Providers without live input report `delivered:false`.
pub(crate) async fn steer_run_handler(
    Path(run_id): Path<String>,
    Json(req): Json<RunSteerRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let delivered = barkcli_core::runtime::live::steer(&run_id, &req.guidance).map_err(|e| e.to_string());
    Ok(Json(steer_body("run_id", &run_id, &req.guidance, delivered)))
}
