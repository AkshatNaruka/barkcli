//! `threads` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Deserialize)]
pub(crate) struct CreateThreadRequest {
    text: String,
    kind: Option<String>,
    backend: Option<String>,
    model: Option<String>,
    mode: Option<String>,
    board: Option<String>,
    #[serde(default)]
    project_root: Option<String>,
    #[serde(default)]
    project_name: Option<String>,
    #[serde(default)]
    workspace_strategy: Option<String>,
}

/// Find the board (inside one project root) that owns `card_id`.
pub(crate) fn thread_board_in_root(
    root: &std::path::Path,
    card_id: &str,
) -> Option<(std::path::PathBuf, String)> {
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("board") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(board) = serde_yaml::from_str::<Board>(&content) {
                if board.cards.iter().any(|c| c.id == card_id) {
                    return Some((root.to_path_buf(), name.to_string()));
                }
            }
        }
    }
    None
}

/// Locate the `(project_root, board)` that owns `card_id`. This makes the
/// thread navigator's global, cross-project rows fully actionable: a thread
/// shown from another checkout can still be renamed, settled, forked, or
/// deleted instead of failing with a spurious "thread not found".
pub(crate) fn resolve_thread_location(
    card_id: &str,
    requested_board: Option<&str>,
) -> Result<Option<(std::path::PathBuf, String)>, ServerError> {
    let current_root = project_root_or_cwd();
    // 1. The explicitly requested board in the current project.
    if let Some(board) = requested_board.map(str::trim).filter(|s| !s.is_empty()) {
        let board = sanitize_name(board)?;
        let path = barkcli_core::storage::board_file::board_path_at(&current_root, &board)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        if path.exists() {
            if let Ok(b) = barkcli_core::storage::board_file::read_board_at(&current_root, &board) {
                if b.cards.iter().any(|c| c.id == card_id) {
                    return Ok(Some((current_root.clone(), board)));
                }
            }
        }
    }
    // 2. Any board in the current project.
    if let Some(found) = thread_board_in_root(&current_root, card_id) {
        return Ok(Some(found));
    }
    // 3. Boards across recently opened projects.
    for root in read_desktop_recent_project_roots() {
        if root == current_root {
            continue;
        }
        if let Some(found) = thread_board_in_root(&root, card_id) {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

pub(crate) async fn list_threads_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let explicit_board = params.name.is_some();
    let board_name = resolve_board_name(&state, params.name)?;
    let summaries = tokio::task::spawn_blocking(move || -> Result<Vec<barkcli_core::threads::ThreadSummary>, String> {
        let current_root = project_root_or_cwd();
        // The global thread stream must include every board in the open project,
        // not only its default board. Otherwise threads living in a secondary
        // board vanish from the list and appear to "disappear" when clicked.
        let mut summaries = if explicit_board {
            barkcli_core::threads::list_threads(&board_name)
                .map_err(|e| e.to_string())?
        } else {
            barkcli_core::threads::list_threads_in_project(&current_root).unwrap_or_default()
        };

        if !explicit_board {
            let mut seen: std::collections::HashSet<String> =
                summaries.iter().map(|s| s.id.clone()).collect();
            for recent_root in read_desktop_recent_project_roots() {
                if recent_root == current_root {
                    continue;
                }
                if let Ok(other_threads) = barkcli_core::threads::list_threads_in_project(&recent_root) {
                    for ts in other_threads {
                        if seen.insert(ts.id.clone()) {
                            summaries.push(ts);
                        }
                    }
                }
            }
            barkcli_core::threads::sort_thread_summaries(&mut summaries);
        }

        Ok(summaries)
    })
    .await
    .map_err(|e| ServerError::internal(e.to_string()))?
    .map_err(ServerError::internal)?;

    Ok(Json(serde_json::to_value(&summaries).unwrap_or(serde_json::json!([]))))
}

pub(crate) async fn get_thread_handler(
    State(_state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    // Threads are global across projects, so resolve the card from whichever
    // board/root actually owns it instead of assuming the open project.
    let location = resolve_thread_location(&card_id, params.name.as_deref())?;
    let (mut card, events, project_root) = match location {
        Some((root, board_name)) => {
            let board = barkcli_core::storage::board_file::read_board_at(&root, &board_name)
                .map_err(|e| ServerError::internal(e.to_string()))?;
            let card = board.cards.into_iter().find(|c| c.id == card_id);
            let events = match card.as_ref() {
                Some(c) => barkcli_core::threads::load_or_init_thread_at(&root, &board_name, c),
                None => Ok(Vec::new()),
            }
            .map_err(|e| ServerError::internal(e.to_string()))?;
            (card, events, Some(root))
        }
        None => (None, Vec::new(), None),
    };

    let fallback_root = project_root.clone().or_else(|| Some(project_root_or_cwd()));
    let (project_root, project_name, workspace_strategy) =
        barkcli_core::threads::extract_thread_project_metadata(
            card.as_ref(),
            &events,
            fallback_root.as_deref(),
        );
    let runs = match project_root.as_deref() {
        Some(root) => {
            let active_root = fallback_root
                .clone()
                .unwrap_or_else(project_root_or_cwd);
            match validate_allowed_project_root(root, &active_root) {
                Ok(validated) => {
                    barkcli_core::runtime::RuntimeStore::from_project_root(&validated)
                        .and_then(|store| store.list_runs(Some(&card_id)))
                        .unwrap_or_default()
                }
                Err(_) => Vec::new(),
            }
        }
        None => Vec::new(),
    };
    Ok(Json(serde_json::json!({
        "id": card_id,
        "card": card,
        "events": events,
        "runs": runs,
        "project_root": project_root,
        "project_name": project_name,
        "workspace_strategy": workspace_strategy,
    })))
}

#[derive(Deserialize)]
pub(crate) struct UpdateThreadRequest {
    #[serde(default)]
    board: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    pinned: Option<bool>,
    #[serde(default)]
    settled: Option<bool>,
}

/// Rename, pin, settle, or reopen a thread. Every action mutates the card so
/// the board and the navigator stay in sync.
pub(crate) async fn update_thread_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<UpdateThreadRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.title.is_none() && req.pinned.is_none() && req.settled.is_none() {
        return Err(ServerError::bad("no thread change requested"));
    }
    let (root, board_name) = resolve_thread_location(&card_id, req.board.as_deref())?
        .ok_or_else(|| ServerError::bad("thread not found"))?;
    let mut updated = None;
    barkcli_core::storage::board_file::update_board_at(&root, &board_name, |board| {
        let card = board
            .cards
            .iter_mut()
            .find(|card| card.id == card_id)
            .ok_or_else(|| anyhow::anyhow!("thread not found"))?;
        let mut changed = false;
        if let Some(title) = req.title.as_ref() {
            let title = title.trim();
            if title.is_empty() {
                anyhow::bail!("title required");
            }
            card.title = title.to_string();
            changed = true;
        }
        if let Some(pinned) = req.pinned {
            if card.pinned != pinned {
                card.pinned = pinned;
                changed = true;
            }
        }
        if let Some(settled) = req.settled {
            if settled && card.column != "done" {
                card.column = "done".to_string();
                changed = true;
            } else if !settled && card.column == "done" {
                card.column = "todo".to_string();
                changed = true;
            }
        }
        card.version += 1;
        if changed {
            card.updated_at = Utc::now();
        }
        updated = Some(card.clone());
        Ok(())
    })
    .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "card": updated,
    })))
}

#[derive(Deserialize)]
pub(crate) struct ForkThreadRequest {
    #[serde(default)]
    board: Option<String>,
    #[serde(default)]
    event_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
}

/// Copy a thread (or its prefix up to `event_id`) into a fresh card. The fork
/// starts in `todo` with no inherited pin or run identity.
pub(crate) async fn fork_thread_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<ForkThreadRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let (root, board_name) = resolve_thread_location(&card_id, req.board.as_deref())?
        .ok_or_else(|| ServerError::bad("thread not found"))?;
    let board = barkcli_core::storage::board_file::read_board_at(&root, &board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let original = board
        .cards
        .iter()
        .find(|card| card.id == card_id)
        .cloned()
        .ok_or_else(|| ServerError::bad("thread not found"))?;

    let threads_dir = root.join(".board").join("threads");
    let mut events = barkcli_core::threads::read_events_from_dir(&threads_dir, &card_id)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    if let Some(event_id) = req.event_id.as_deref() {
        let index = events
            .iter()
            .position(|event| event.id == event_id)
            .ok_or_else(|| ServerError::bad("fork point not found in this thread"))?;
        events.truncate(index + 1);
    }

    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{} (fork)", original.title));
    let mut new_id = String::new();
    barkcli_core::storage::board_file::update_board_at(&root, &board_name, |board| {
        let existing: Vec<String> = board.cards.iter().map(|card| card.id.clone()).collect();
        new_id = barkcli_core::util::slug::unique_slug(&title, &existing);
        let mut card = original.clone();
        card.id = new_id.clone();
        card.title = title.clone();
        card.column = "todo".to_string();
        card.pinned = false;
        card.version = 1;
        card.created_at = Utc::now();
        card.updated_at = Utc::now();
        board.cards.push(card);
        Ok(())
    })
    .map_err(|e| ServerError::internal(e.to_string()))?;

    for (index, event) in events.iter().enumerate() {
        let mut copy = barkcli_core::threads::ThreadEvent::new(
            &new_id,
            event.kind.clone(),
            &event.author,
            &event.text,
            event.data.clone(),
        );
        copy.seq = index as u64 + 1;
        copy.created_at = event.created_at.clone();
        barkcli_core::threads::append_event_to_dir(&threads_dir, &new_id, &copy)
            .map_err(|e| ServerError::internal(e.to_string()))?;
    }

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "thread_id": new_id,
        "card_id": new_id,
    })))
}

pub(crate) async fn delete_thread_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if state.chat.lock().map(|chats| chats.contains_key(&card_id)).unwrap_or(false) {
        return Err(ServerError::bad("Stop the active reply before deleting this thread."));
    }
    let (root, board_name) = resolve_thread_location(&card_id, params.name.as_deref())?
        .ok_or_else(|| ServerError::bad("thread not found"))?;
    let runs = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .and_then(|store| store.list_runs(Some(&card_id)))
        .unwrap_or_default();
    if runs.iter().any(|run| {
        matches!(run.status.as_str(), "queued" | "starting" | "running" | "waiting")
    }) {
        return Err(ServerError::bad("Stop the active build before deleting this thread."));
    }
    barkcli_core::storage::board_file::update_board_at(&root, &board_name, |board| {
        board.cards.retain(|card| card.id != card_id);
        Ok(())
    })
    .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = barkcli_core::threads::delete_thread_file_at(&root, &card_id);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true})))
}

pub(crate) async fn list_thread_runs_handler(
    Path(card_id): Path<String>,
    Query(params): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = resolve_thread_location(&card_id, params.name.as_deref())?
        .map(|(root, _board)| root)
        .unwrap_or_else(project_root_or_cwd);
    let runs = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .list_runs(Some(&card_id))
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(runs).unwrap_or(serde_json::json!([]))))
}

#[derive(Deserialize)]
pub(crate) struct StartThreadRunRequest {
    #[serde(flatten)]
    run: barkcli_core::runtime::CreateRunRequest,
    plan_event_id: Option<String>,
}

pub(crate) async fn start_thread_run_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<StartThreadRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let _intake = barkcli_core::util::lock::FileLock::acquire(
        &barkcli_core::storage::board_dir::find_board_dir()
            .map_err(|error| ServerError::internal(error.to_string()))?.join("thread-turn-intake"),
    ).map_err(|error| ServerError::internal(error.to_string()))?;
    if state.chat.lock().map_err(|_| ServerError::internal("chat state is poisoned"))?.contains_key(&card_id) {
        return Err(ServerError::bad("This thread is waiting for a reply. Stop it or wait before building."));
    }
    let current_root = project_root_or_cwd();
    let (root, board_name) = match resolve_thread_location(&card_id, params.name.as_deref())? {
        Some(location) => location,
        None => (
            current_root.clone(),
            resolve_board_name(&state, params.name)?,
        ),
    };
    let threads_dir = root.join(".board").join("threads");
    if let Some(expected) = req.plan_event_id.as_deref() {
        let events =
            barkcli_core::threads::read_events_from_dir(&threads_dir, &card_id).unwrap_or_default();
        let latest = events.iter().rev().find(|event| matches!(event.kind,
            barkcli_core::threads::ThreadEventKind::PlanProposed | barkcli_core::threads::ThreadEventKind::PlanApproved));
        if !latest.is_some_and(|event| event.id == expected && event.kind == barkcli_core::threads::ThreadEventKind::PlanProposed) {
            return Err(ServerError::bad("This plan changed or was already approved. Reload it before building."));
        }
    }
    let tx = state.thread_tx.clone();
    let sink: barkcli_core::runtime::ThreadSink = Arc::new(move |event| {
        let _ = tx.send(event);
    });
    // Resolve the thread's project root so execution (worktree/gate/merge) runs
    // in the correct project context, not just the server's current project.
    let events =
        barkcli_core::threads::read_events_from_dir(&threads_dir, &card_id).unwrap_or_default();
    let board = barkcli_core::storage::board_file::read_board_at(&root, &board_name).ok();
    let card = board.as_ref().and_then(|b| b.cards.iter().find(|c| c.id == card_id).cloned());
    let (project_root, _, _) = barkcli_core::threads::extract_thread_project_metadata(
        card.as_ref(),
        &events,
        Some(&root),
    );
    let service = if let Some(ref project_root) = project_root {
        let validated = validate_allowed_project_root(project_root, &root)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        barkcli_core::runtime::RunService::from_project_root(&board_name, &validated)
            .or_else(|_| barkcli_core::runtime::RunService::from_project_root(&board_name, &root))
            .map_err(|e| ServerError::internal(e.to_string()))?
    } else {
        barkcli_core::runtime::RunService::from_project_root(&board_name, &root)
            .map_err(|e| ServerError::internal(e.to_string()))?
    };
    let mut run_request = req.run;
    if let Some(plan_id) = req.plan_event_id.as_deref() {
        // Approve and Run must execute the plan the user actually reviewed,
        // not the raw follow-up text left in the composer.
        let events = barkcli_core::threads::read_events_from_dir(&threads_dir, &card_id)
            .unwrap_or_default();
        if let Some(event) = events.iter().find(|event| event.id == plan_id) {
            if let Some(prompt) = event
                .data
                .as_ref()
                .and_then(|data| barkcli_core::agent::planning::prompt_from_proposal(data))
            {
                run_request.prompt = Some(prompt);
            }
        }
    }
    // Guard: don't spin up an isolated worktree/gate run for a simple
    // question. This keeps "tell me about this project" fast and cheap.
    let prompt_text = run_request
        .prompt
        .as_deref()
        .or_else(|| card.as_ref().map(|c| c.title.as_str()))
        .unwrap_or("");
    if barkcli_core::runtime::intent::is_simple_question(prompt_text) {
        return Err(ServerError::bad(
            "This looks like a question, not a code change. Switch to Ask for a fast answer (no worktree).",
        ));
    }
    let run = service
        .start_for_card(&card_id, run_request, Some(sink))
        .map_err(|e| ServerError::bad(e.to_string()))?;
    if let Some(plan_id) = req.plan_event_id {
        let event = barkcli_core::threads::ThreadEvent::new(&card_id,
            barkcli_core::threads::ThreadEventKind::PlanApproved, "you", "Plan approved; build started",
            Some(serde_json::json!({ "plan_event_id": plan_id, "run_id": run.id })));
        let _ = barkcli_core::threads::append_event_to_dir(&threads_dir, &card_id, &event);
        let _ = state.thread_tx.send(event);
        let mut planner = barkcli_core::agent::autopilot::AutopilotState::load_at(&root, &board_name);
        planner.proposals.remove(&card_id);
        if !planner.approved.contains(&card_id) { planner.approved.push(card_id.clone()); }
        let _ = planner.save_at(&root);
    }
    broadcast_contribution(&state.tx, "contribution_published", &run.id);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(run).unwrap_or(serde_json::json!(null))))
}

#[derive(Deserialize)]
pub(crate) struct SecretValue {
    key: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
pub(crate) struct AnswerThreadQuestionRequest {
    /// One entry per question, each a list of selected/typed answers.
    #[serde(default)]
    answers: Vec<Vec<String>>,
    /// Credentials requested with a `bark-secret` block.
    #[serde(default)]
    secrets: Vec<SecretValue>,
    /// Specific question event; defaults to the newest pending one.
    #[serde(default)]
    question_event_id: Option<String>,
}

pub(crate) async fn answer_thread_question_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<AnswerThreadQuestionRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    // Threads are global across projects; read the transcript from the root
    // that actually owns this card instead of the open project.
    let questions_dir = match resolve_thread_location(&card_id, None)? {
        Some((root, _)) => root.join(".board").join("threads"),
        None => barkcli_core::storage::board_dir::find_board_dir()
            .map_err(|error| ServerError::internal(error.to_string()))?
            .join("threads"),
    };
    let events = barkcli_core::threads::read_events_from_dir(&questions_dir, &card_id)
        .map_err(|error| ServerError::internal(error.to_string()))?;

    let pending = pending_question_event(&events, req.question_event_id.as_deref()).cloned();

    let question = pending.ok_or_else(|| ServerError::bad("no pending question in this thread"))?;
    let data = question.data.clone().unwrap_or(serde_json::Value::Null);
    let kind = data
        .get("kind")
        .and_then(|value| value.as_str())
        .unwrap_or("question");

    let mut resume_parts: Vec<String> = Vec::new();
    let mut event_text = String::new();
    let mut secrets_set: Vec<String> = Vec::new();

    if kind == "secret" {
        let requested: Vec<barkcli_core::runtime::question::SecretRequest> =
            serde_json::from_value(data.get("secrets").cloned().unwrap_or(serde_json::Value::Null))
                .unwrap_or_default();
        let mut settings = barkcli_core::settings::load();
        for item in &req.secrets {
            if item.value.trim().is_empty() {
                continue;
            }
            settings.set_secret(&item.key, &item.value);
            secrets_set.push(barkcli_core::settings::normalize_env_key(&item.key));
        }
        if secrets_set.is_empty() {
            return Err(ServerError::bad("a value is required for at least one credential"));
        }
        barkcli_core::settings::save(&settings)
            .map_err(|error| ServerError::internal(error.to_string()))?;
        let _ = requested;
        resume_parts.push(barkcli_core::runtime::question::secrets_to_text(
            &secrets_set,
        ));
        event_text = format!("Supplied credentials: {}", secrets_set.join(", "));
    } else {
        let prompts: Vec<barkcli_core::runtime::question::QuestionPrompt> =
            serde_json::from_value(data.get("questions").cloned().unwrap_or(serde_json::Value::Null))
                .unwrap_or_default();
        let has_answer = req
            .answers
            .iter()
            .any(|answer| answer.iter().any(|item| !item.trim().is_empty()));
        if !has_answer {
            return Err(ServerError::bad("at least one answer is required"));
        }
        resume_parts.push(barkcli_core::runtime::question::answers_to_text(
            &prompts,
            &req.answers,
        ));
        event_text = prompts
            .iter()
            .enumerate()
            .map(|(index, prompt)| {
                let answer = req
                    .answers
                    .get(index)
                    .map(|values| values.join(", "))
                    .unwrap_or_default();
                format!(
                    "{}: {}",
                    prompt.header,
                    if answer.is_empty() { "Unanswered" } else { answer.as_str() }
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        if event_text.chars().count() > 600 {
            event_text = event_text.chars().take(597).collect::<String>() + "…";
        }
    }

    // Secrets must never be written into the thread log.
    let mut event = barkcli_core::threads::ThreadEvent::new(
        &card_id,
        barkcli_core::threads::ThreadEventKind::Answer,
        "you",
        &event_text,
        Some(serde_json::json!({
            "question_event_id": question.id,
            "answers": req.answers,
            "secrets_set": secrets_set,
        })),
    );
    event.parent_event_id = Some(question.id.clone());
    let _ = barkcli_core::threads::append_event_to_dir(&questions_dir, &card_id, &event);
    let _ = state.thread_tx.send(event.clone());

    Ok(Json(serde_json::json!({
        "ok": true,
        "event": event,
        "resume_text": resume_parts.join("\n\n"),
        "secrets_set": secrets_set,
    })))
}


pub(crate) async fn create_thread_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateThreadRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err(ServerError::bad("text required"));
    }
    let board_name = resolve_board_name(&state, req.board.clone())?;
    let b_name = req.backend.unwrap_or_else(|| "board".to_string()).to_lowercase();
    let k_name = req.kind.unwrap_or_else(|| "feature".to_string()).to_lowercase();
    let mode = req.mode.unwrap_or_else(|| "plan_first".to_string()).to_lowercase();
    let workspace_strategy = req
        .workspace_strategy
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "root".to_string());

    let default_root = project_root_or_cwd();
    let resolved_project_root = if workspace_strategy == "scratch" && req.project_root.is_none() {
        None
    } else if let Some(raw_root) = req
        .project_root
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let validated = validate_allowed_project_root(raw_root, &default_root)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        Some(validated.display().to_string())
    } else {
        let canon_default =
            std::fs::canonicalize(&default_root).unwrap_or_else(|_| default_root.clone());
        Some(canon_default.display().to_string())
    };
    let resolved_project_name = req
        .project_name
        .as_deref()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            if workspace_strategy == "scratch" && resolved_project_root.is_none() {
                Some("Scratch".to_string())
            } else {
                resolved_project_root.as_deref().and_then(|r| {
                    std::path::Path::new(r)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| s.to_string())
                })
            }
        });

    let mut card_id = String::new();
    barkcli_core::storage::board_file::update_board(&board_name, |b| {
        let existing_ids: Vec<String> = b.cards.iter().map(|c| c.id.clone()).collect();
        let fresh_id = barkcli_core::util::slug::unique_slug(text, &existing_ids);
        card_id = fresh_id.clone();
        let mut card = barkcli_core::models::card::Card::new(&fresh_id, text, "todo");
        card.description = Some(text.to_string());
        card.assignee = Some(b_name.clone());
        let mut labels = vec![format!("agent:{}", b_name), format!("type:{}", k_name)];
        if let Some(ref pname) = resolved_project_name {
            labels.push(format!("project:{}", pname));
        }
        labels.push(format!("workspace:{}", workspace_strategy));
        card.labels = labels;
        b.cards.push(card);
        Ok(())
    }).map_err(|e| ServerError::internal(e.to_string()))?;

    let user_event = barkcli_core::threads::ThreadEvent::new(
        &card_id,
        barkcli_core::threads::ThreadEventKind::User,
        "you",
        text,
        Some(serde_json::json!({
            "backend": b_name,
            "model": req.model,
            "kind": k_name,
            "mode": mode,
            "project_root": resolved_project_root,
            "project_name": resolved_project_name,
            "workspace_strategy": workspace_strategy,
        })),
    );
    let _ = barkcli_core::threads::append_event(&card_id, &user_event);
    let _ = state.thread_tx.send(user_event.clone());

    if mode == "chat" || mode == "build" {
        // A read-only conversation, not an implementation intent. The first
        // reply comes from /api/threads/:id/chat.
    } else if mode == "plan_and_run" || mode == "auto" {
        // Auto-route: question => answer in chat (no worktree). Action => run.
        if barkcli_core::runtime::intent::is_simple_question(text) {
            // Downgrade to chat: the client can fetch a reply via /chat.
            // Record a hint event so the UI is not silent.
            let hint = barkcli_core::threads::ThreadEvent::new(
                &card_id,
                barkcli_core::threads::ThreadEventKind::Custom("system".into()),
                "barkcli",
                "This looks like a question. Answering in chat (no worktree/build run).",
                Some(serde_json::json!({ "auto_routed": "chat", "reason": "question_intent" })),
            );
            let _ = barkcli_core::threads::append_event(&card_id, &hint);
            let _ = state.thread_tx.send(hint);
        } else {
            let tx = state.thread_tx.clone();
            let sink: barkcli_core::runtime::ThreadSink = Arc::new(move |event| { let _ = tx.send(event); });
            barkcli_core::runtime::RunService::from_project(&board_name)
                .and_then(|service| service.start_for_card(&card_id, barkcli_core::runtime::CreateRunRequest {
                    provider: Some(b_name.clone()), model: req.model.clone(), ..Default::default()
                }, Some(sink)))
                .map_err(|error| ServerError::bad(error.to_string()))?;
        }
    } else {
        // Plan mode: research the project with a read-only agent, then present
        // a real plan for approval. The fallback inside spawn_planning_turn
        // keeps the offline heuristic available if the agent cannot run.
        let planner_provider = if b_name.is_empty() || b_name == "board" {
            "opencode".to_string()
        } else {
            b_name.clone()
        };
        let planning_root = resolved_project_root
            .as_deref()
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| default_root.clone());
        let planner_threads_dir = planning_root.join(".board").join("threads");
        if let Err(error) = spawn_planning_turn(
            state.clone(),
            card_id.clone(),
            text.to_string(),
            planning_root,
            board_name.clone(),
            planner_provider,
            req.model.clone(),
            planner_threads_dir,
            "planner".to_string(),
        ) {
            let message = error.message.to_lowercase();
            if message.contains("already working")
                || message.contains("auth")
                || message.contains("api key")
                || message.contains("401")
            {
                return Err(error);
            }
            // A hard failure still yields something reviewable rather than a
            // dead thread; the user can Request Changes to refine it.
            let mut st = barkcli_core::agent::autopilot::AutopilotState::load(&board_name);
            if let Ok(proposal) = st.propose(&board_name, &card_id, "barkcli (offline)") {
                let plan_ev = barkcli_core::threads::ThreadEvent::new(
                    &card_id,
                    barkcli_core::threads::ThreadEventKind::PlanProposed,
                    "barkcli",
                    format!("Offline plan (agent unavailable: {})", error.message),
                    Some(serde_json::to_value(&proposal).unwrap_or_default()),
                );
                let _ = barkcli_core::threads::append_event(&card_id, &plan_ev);
                let _ = state.thread_tx.send(plan_ev);
            }
        }
    }

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "thread_id": card_id,
        "card_id": card_id,
        "board": board_name,
        "backend": b_name,
        "status": "created",
        "project_root": resolved_project_root,
        "project_name": resolved_project_name,
        "workspace_strategy": workspace_strategy,
    })))
}

#[derive(Deserialize)]
pub(crate) struct PostMessageRequest {
    text: String,
    author: Option<String>,
    board: Option<String>,
    backend: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    attachments: Option<serde_json::Value>,
}

pub(crate) async fn post_thread_message_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<PostMessageRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let text = req.text.trim();
    if text.is_empty() {
        return Err(ServerError::bad("message text required"));
    }
    let author = req.author.unwrap_or_else(|| "you".to_string());
    let user_ev = barkcli_core::threads::ThreadEvent::new(
        &card_id,
        barkcli_core::threads::ThreadEventKind::User,
        &author,
        text,
        Some(serde_json::json!({
            "backend": req.backend,
            "model": req.model,
            "mode": req.mode,
            "attachments": req.attachments,
        })),
    );
    let current_root = project_root_or_cwd();
    let (root, board_name) = match resolve_thread_location(&card_id, req.board.as_deref())? {
        Some(location) => location,
        None => (
            current_root.clone(),
            resolve_board_name(&state, req.board)?,
        ),
    };

    let threads_dir = root.join(".board").join("threads");
    barkcli_core::threads::append_event_to_dir(&threads_dir, &card_id, &user_ev)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.thread_tx.send(user_ev.clone());

    // Planning is explicit. Ordinary messages never infer execution approval
    // from words such as "yes" or "proceed".
    if req.mode.as_deref() == Some("plan_first") {
        barkcli_core::storage::board_file::update_board_at(&root, &board_name, |board| {
            let card = board.cards.iter_mut().find(|card| card.id == card_id)
                .ok_or_else(|| anyhow::anyhow!("thread card not found"))?;
            let previous = card.description.clone().unwrap_or_default();
            card.description = Some(format!("{previous}\n\nChange request:\n{text}"));
            card.touch();
            Ok(())
        }).map_err(|error| ServerError::bad(error.to_string()))?;
        let planner_provider = match req.backend.as_deref().unwrap_or("").to_lowercase().as_str() {
            "" | "board" => "opencode".to_string(),
            "claude" => "claude-code".to_string(),
            other => other.to_string(),
        };
        if let Err(error) = spawn_planning_turn(
            state.clone(),
            card_id.clone(),
            text.to_string(),
            root.clone(),
            board_name.clone(),
            planner_provider,
            req.model.clone(),
            threads_dir.clone(),
            "barkcli".to_string(),
        ) {
            // A busy or unauthenticated provider is a real failure, not an
            // occasion to fabricate a plan that never ran.
            let message = error.message.to_lowercase();
            if message.contains("already working")
                || message.contains("auth")
                || message.contains("api key")
                || message.contains("401")
            {
                return Err(error);
            }
            let mut planner = barkcli_core::agent::autopilot::AutopilotState::load(&board_name);
            if let Ok(proposal) = planner.propose(&board_name, &card_id, "barkcli (offline)") {
                let event = barkcli_core::threads::ThreadEvent::new(&card_id,
                    barkcli_core::threads::ThreadEventKind::PlanProposed, "barkcli",
                    format!("Offline plan (agent unavailable: {})", error.message),
                    serde_json::to_value(&proposal).ok());
                barkcli_core::threads::append_event_to_dir(&threads_dir, &card_id, &event)
                    .map_err(|error| ServerError::internal(error.to_string()))?;
                let _ = state.thread_tx.send(event);
            }
        }
    }
    let _ = state.tx.send("reload".into());
    return Ok(Json(serde_json::to_value(&user_ev).unwrap_or_default()));
}

#[derive(Deserialize)]
pub(crate) struct StreamQuery {
    after_seq: Option<u64>,
}

pub(crate) async fn stream_thread_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(params): Query<StreamQuery>,
) -> Sse<impl futures::Stream<Item = Result<Event, std::convert::Infallible>>> {
    // Subscribe before the disk snapshot so events arriving during that read
    // are replayed rather than lost. Clients deduplicate persisted event ids.
    let rx = state.thread_tx.subscribe();
    let after_seq = params.after_seq.unwrap_or(0);
    // Resolve the owning root so cross-project threads replay from the right
    // transcript instead of the open project's thread directory.
    let existing_events = match resolve_thread_location(&card_id, None).ok().flatten() {
        Some((root, _)) => barkcli_core::threads::read_events_from_dir(
            &root.join(".board").join("threads"),
            &card_id,
        ),
        None => barkcli_core::threads::read_events(&card_id),
    }
    .unwrap_or_default()
    .into_iter()
    .filter(|ev| ev.seq == 0 || ev.seq > after_seq)
    .collect::<Vec<_>>();
    let cid = card_id.clone();
    let initial_stream = futures::stream::iter(existing_events.into_iter().map(|ev| {
        Ok(Event::default().json_data(&ev).unwrap_or_else(|_| Event::default().data("{}")))
    }));

    let live_stream = futures::stream::unfold((rx, cid, after_seq), |(mut rx, cid, after_seq)| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if ev.card_id == cid && (ev.seq == 0 || ev.seq > after_seq) {
                        let sse_ev: Result<Event, std::convert::Infallible> = Ok(
                            Event::default().json_data(&ev).unwrap_or_else(|_| Event::default().data("{}"))
                        );
                        return Some((sse_ev, (rx, cid, after_seq)));
                    }
                }
                Err(_) => return None,
            }
        }
    });

    let combined = initial_stream.chain(live_stream);
    Sse::new(combined).keep_alive(KeepAlive::default())
}
