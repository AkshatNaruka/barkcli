//! `chat` routes: read-only chat and planning turns (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Deserialize)]
pub(crate) struct ChatThreadRequest {
    text: String,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    files: Vec<String>,
    #[serde(default)]
    skip_user_event: bool,
    #[serde(default)]
    board: Option<String>,
    #[serde(default)]
    attachments: Option<serde_json::Value>,
}

/// Root-scoped event persistence for chat replies. Replies for a thread that
/// lives in another checkout land in that project's transcript.
pub(crate) fn persist_chat_event_at(
    dir: &std::path::Path,
    card_id: &str,
    tx: &broadcast::Sender<barkcli_core::threads::ThreadEvent>,
    event: &barkcli_core::threads::ThreadEvent,
) {
    let _ = barkcli_core::threads::append_event_to_dir(dir, card_id, event);
    let _ = tx.send(event.clone());
}

/// Start a research-and-plan turn. The agent runs read-only in the owning
/// checkout, inspects the repository, and returns a structured plan. When it
/// finishes we emit a `PlanProposed` event in the exact shape the existing
/// approval gate already consumes. On any failure we fall back to the offline
/// planner so Plan mode never leaves the user with nothing to approve.
pub(crate) fn spawn_planning_turn(
    state: Arc<AppState>,
    card_id: String,
    request_text: String,
    root: std::path::PathBuf,
    board_name: String,
    provider: String,
    model: Option<String>,
    threads_dir: std::path::PathBuf,
    proposed_by: String,
) -> std::result::Result<String, ServerError> {
    use barkcli_core::agent::planning::{into_proposal, parse_response, planning_prompt};

    if state
        .chat
        .lock()
        .map_err(|_| ServerError::internal("chat state is poisoned"))?
        .contains_key(&card_id)
    {
        return Err(ServerError::bad(
            "this thread is already working; stop it or wait before planning again",
        ));
    }

    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let adapter = registry
        .get(&provider)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider}")))?;
    let status = adapter.probe();
    if !status.available {
        return Err(ServerError::bad(format!(
            "{} is not installed. Install it or choose another local agent.",
            status.name
        )));
    }
    if status.authenticated == Some(false) {
        return Err(ServerError::bad(
            status
                .auth_hint
                .clone()
                .unwrap_or_else(|| format!("{} is not signed in.", status.name)),
        ));
    }

    let skill = barkcli_core::skills::SkillRegistry::load_all(Some(&board_name))
        .ok()
        .and_then(|registry| registry.get("planning").map(|skill| skill.content.clone()));
    // Providers do not reliably surface a final Assistant event for plan
    // agents, so the plan is handed back through one dedicated metadata file.
    let plan_slug = barkcli_core::util::slug::to_slug(&card_id);
    let plan_path = root.join(".board").join("plans").join(format!("{plan_slug}.json"));
    if let Some(parent) = plan_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(&plan_path);
    let plan_path_display = plan_path.display().to_string();
    let research_prompt = planning_prompt(
        &request_text,
        &card_id,
        skill.as_deref(),
        Some(&plan_path_display),
    );

    let prepared = barkcli_core::runtime::chat::prepare_chat_in_root(
        &root,
        &barkcli_core::runtime::ChatRequest {
            card_id: card_id.clone(),
            text: research_prompt,
            provider: provider.clone(),
            model: model.clone(),
            files: Vec::new(),
            board_name: Some(board_name.clone()),
            planning: true,
        },
    )
    .map_err(|error| ServerError::internal(error.to_string()))?;

    let turn_id = prepared.turn_id.clone();
    let final_text = Arc::new(StdMutex::new(String::new()));
    let stream_buffer = Arc::new(StdMutex::new(String::new()));
    let saw_final = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let tx_sink = state.thread_tx.clone();
    let dir_sink = threads_dir.clone();
    let card_sink = card_id.clone();
    let turn_sink = turn_id.clone();
    let provider_sink = provider.clone();
    let final_sink = final_text.clone();
    let stream_sink = stream_buffer.clone();
    let saw_final_sink = saw_final.clone();
    let sink: barkcli_core::runtime::EventSink = Arc::new(move |event| match event {
        barkcli_core::runtime::RuntimeEvent::Assistant { text, partial } => {
            if partial {
                if let Ok(mut buffer) = stream_sink.lock() {
                    buffer.push_str(&text);
                }
                let mut delta = barkcli_core::threads::ThreadEvent::new(
                    &card_sink,
                    barkcli_core::threads::ThreadEventKind::AssistantDelta,
                    &provider_sink,
                    text.clone(),
                    None,
                );
                delta.run_id = Some(turn_sink.clone());
                delta.turn_id = Some(turn_sink.clone());
                let _ = tx_sink.send(delta);
            } else {
                if let Ok(mut buffer) = final_sink.lock() {
                    *buffer = text.clone();
                }
                saw_final_sink.store(true, Ordering::SeqCst);
            }
        }
        barkcli_core::runtime::RuntimeEvent::ToolCall { .. } => {
            let mut ev = barkcli_core::threads::ThreadEvent::new(
                &card_sink,
                barkcli_core::threads::ThreadEventKind::ToolCall,
                &provider_sink,
                event.summary(),
                serde_json::to_value(&event).ok(),
            );
            ev.run_id = Some(turn_sink.clone());
            ev.turn_id = Some(turn_sink.clone());
            persist_chat_event_at(&dir_sink, &card_sink, &tx_sink, &ev);
        }
        barkcli_core::runtime::RuntimeEvent::Failed { message, .. } => {
            let mut ev = barkcli_core::threads::ThreadEvent::new(
                &card_sink,
                barkcli_core::threads::ThreadEventKind::RunFailed,
                &provider_sink,
                message.clone(),
                None,
            );
            ev.run_id = Some(turn_sink.clone());
            ev.turn_id = Some(turn_sink.clone());
            persist_chat_event_at(&dir_sink, &card_sink, &tx_sink, &ev);
        }
        _ => {}
    });

    let handle = adapter
        .start(prepared.start.clone(), sink)
        .map_err(|error| ServerError::bad(error.to_string()))?;
    let pid = handle.pid();

    let start_ev = {
        let mut event = barkcli_core::threads::ThreadEvent::new(
            &card_id,
            barkcli_core::threads::ThreadEventKind::RunStarted,
            &provider,
            format!("{} is researching the project…", status.name),
            Some(serde_json::json!({ "mode": "plan" })),
        );
        event.run_id = Some(turn_id.clone());
        event.turn_id = Some(turn_id.clone());
        persist_chat_event_at(&threads_dir, &card_id, &state.thread_tx, &event);
    };
    let _ = start_ev;

    state
        .chat
        .lock()
        .map_err(|_| ServerError::internal("chat state is poisoned"))?
        .insert(
            card_id.clone(),
            ChatRuntime {
                pid,
                turn_id: turn_id.clone(),
                provider: provider.clone(),
            },
        );

    let done_state = state.clone();
    let done_card = card_id.clone();
    let done_dir = threads_dir.clone();
    let done_turn = turn_id.clone();
    let done_board = board_name.clone();
    let done_provider = provider.clone();
    let done_text = final_text.clone();
    let done_stream = stream_buffer.clone();
    let done_saw = saw_final.clone();
    let done_plan_path = plan_path.clone();
    std::thread::spawn(move || {
        let outcome = handle.wait();
        let body = if done_saw.load(Ordering::SeqCst) {
            done_text.lock().map(|v| v.clone()).unwrap_or_default()
        } else {
            // Some providers only stream deltas and never emit a final
            // Assistant event. Reassemble the streamed answer from them.
            done_stream.lock().map(|v| v.clone()).unwrap_or_default()
        };
        let from_file = std::fs::read_to_string(&done_plan_path)
            .ok()
            .and_then(|text| parse_response(&text).ok());
        let proposal = from_file
            .or_else(|| parse_response(&body).ok())
            .map(|plan| {
                // The file is a one-shot handoff; do not let a later turn
                // accidentally reuse the same plan.
                let _ = std::fs::remove_file(&done_plan_path);
                into_proposal(plan, &done_card, &done_card, &proposed_by)
            })
            .or_else(|| {
            // Offline fallback keeps the approval gate functional when the
            // agent is unavailable or ignores the JSON contract.
            let mut planner = barkcli_core::agent::autopilot::AutopilotState::load(&done_board);
            planner.propose(&done_board, &done_card, &proposed_by).ok()
        });

        if let Some(proposal) = proposal {
            let mut event = barkcli_core::threads::ThreadEvent::new(
                &done_card,
                barkcli_core::threads::ThreadEventKind::PlanProposed,
                "barkcli",
                "Plan ready for review".to_string(),
                serde_json::to_value(&proposal).ok(),
            );
            event.run_id = Some(done_turn.clone());
            event.turn_id = Some(done_turn.clone());
            persist_chat_event_at(&done_dir, &done_card, &done_state.thread_tx, &event);
            let _ = done_state.tx.send("reload".to_string());
        } else if let Err(error) = outcome {
            let mut event = barkcli_core::threads::ThreadEvent::new(
                &done_card,
                barkcli_core::threads::ThreadEventKind::RunFailed,
                &done_provider,
                format!("Planning failed: {error}"),
                None,
            );
            event.run_id = Some(done_turn.clone());
            event.turn_id = Some(done_turn.clone());
            persist_chat_event_at(&done_dir, &done_card, &done_state.thread_tx, &event);
        }

        let mut done = barkcli_core::threads::ThreadEvent::new(
            &done_card,
            // The web composer treats `chat_done` as the unlock sentinel for
            // any `chat_*` turn, including research/planning turns.
            barkcli_core::threads::ThreadEventKind::Custom("chat_done".into()),
            "barkcli",
            String::new(),
            Some(serde_json::json!({ "turn_id": done_turn })),
        );
        done.run_id = Some(done_turn.clone());
        done.turn_id = Some(done_turn.clone());
        persist_chat_event_at(&done_dir, &done_card, &done_state.thread_tx, &done);
        if let Ok(mut chat) = done_state.chat.lock() {
            chat.remove(&done_card);
        }
    });

    Ok(turn_id)
}

/// One read-only conversation turn with the selected local agent CLI.
/// The provider runs in the project root with `plan` permissions; it never
/// gets a worktree, a commit, or a merge. Build work still goes through the
/// worktree runner.
pub(crate) async fn chat_thread_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<ChatThreadRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let _intake = barkcli_core::util::lock::FileLock::acquire(
        &barkcli_core::storage::board_dir::find_board_dir()
            .map_err(|error| ServerError::internal(error.to_string()))?.join("thread-turn-intake"),
    ).map_err(|error| ServerError::internal(error.to_string()))?;
    let text = req.text.trim().to_string();
    if text.is_empty() {
        return Err(ServerError::bad("message text required"));
    }
    if state
        .chat
        .lock()
        .map_err(|_| ServerError::internal("chat state is poisoned"))?
        .contains_key(&card_id)
    {
        return Err(ServerError::bad(
            "this thread is already waiting for a reply; stop it or wait",
        ));
    }

    let current_root = project_root_or_cwd();
    let (root, board_name) = match resolve_thread_location(&card_id, req.board.clone().as_deref()) {
        Some(location) => location,
        None => (
            current_root.clone(),
            resolve_board_name(&state, req.board.clone())?,
        ),
    };
    let threads_dir = root.join(".board").join("threads");
    let store = barkcli_core::runtime::RuntimeStore::from_project_root(&root)
        .map_err(|error| ServerError::internal(error.to_string()))?;
    if store.list_runs(Some(&card_id)).map_err(|error| ServerError::internal(error.to_string()))?
        .iter().any(|run| !run.status.is_terminal()) {
        return Err(ServerError::bad("This thread is building. Stop it or wait before asking."));
    }
    let provider = match req.provider.as_deref().unwrap_or("opencode").to_lowercase().as_str() {
        "claude" | "claude-code" => "claude-code".to_string(),
        other => other.to_string(),
    };
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let adapter = registry
        .get(&provider)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider}")))?;
    let status = adapter.probe();
    if !status.available {
        return Err(ServerError::bad(format!(
            "{} is not installed. Install it or choose another local agent.",
            status.name
        )));
    }
    if status.authenticated == Some(false) {
        return Err(ServerError::bad(
            status
                .auth_hint
                .clone()
                .unwrap_or_else(|| format!("{} is not signed in.", status.name)),
        ));
    }
    let board = barkcli_core::storage::board_file::read_board_at(&root, &board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    if !board.cards.iter().any(|card| card.id == card_id) {
        return Err(ServerError::bad(format!("card '{card_id}' not found")));
    }

    let user_ev = barkcli_core::threads::ThreadEvent::new(
        &card_id,
        barkcli_core::threads::ThreadEventKind::User,
        "you",
        &text,
        Some(serde_json::json!({
            "mode": "ask",
            "provider": provider,
            "backend": provider,
            "model": req.model,
            "files": req.files,
            "attachments": req.attachments,
        })),
    );
    if !req.skip_user_event {
        persist_chat_event_at(&threads_dir, &card_id, &state.thread_tx, &user_ev);
    }

    let card_ref = board.cards.iter().find(|c| c.id == card_id);
    let existing_events =
        barkcli_core::threads::read_events_from_dir(&threads_dir, &card_id).unwrap_or_default();
    let default_root = root.clone();
    let (thread_project_root, _, _) = barkcli_core::threads::extract_thread_project_metadata(
        card_ref,
        &existing_events,
        Some(&default_root),
    );
    let chat_root = thread_project_root
        .as_deref()
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or(default_root);

    let prepared = barkcli_core::runtime::chat::prepare_chat_in_root(
        &chat_root,
        &barkcli_core::runtime::ChatRequest {
            card_id: card_id.clone(),
            text: text.clone(),
            provider: provider.clone(),
            model: req.model.clone(),
            files: req.files.clone(),
            board_name: Some(board_name.clone()),
            planning: false,
        },
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;
    let turn_id = prepared.turn_id.clone();
    let session = Arc::new(StdMutex::new(prepared.session.clone()));
    let session_for_sink = session.clone();
    let buffer = Arc::new(StdMutex::new(String::new()));
    let buffer_for_sink = buffer.clone();
    let final_seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let final_for_sink = final_seen.clone();
    let failed_seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let failed_for_sink = failed_seen.clone();
    let tx_for_sink = state.thread_tx.clone();
    let threads_dir_for_sink = threads_dir.clone();
    let card_for_sink = card_id.clone();
    let turn_for_sink = turn_id.clone();
    let provider_for_sink = provider.clone();
    let model_for_sink = prepared.start.model.clone();
    let sink: barkcli_core::runtime::EventSink = Arc::new(move |event| {
        match &event {
            barkcli_core::runtime::RuntimeEvent::Assistant { text, partial } => {
                if *partial {
                    let mut hold = false;
                    if let Ok(mut buffer) = buffer_for_sink.lock() {
                        buffer.push_str(text);
                        // Once the reply starts a question block, stop
                        // streaming: the raw JSON must never reach the
                        // transcript. The final event replaces this bubble.
                        hold = barkcli_core::runtime::question::contains_marker(&buffer);
                    }
                    if !hold {
                        let mut delta = barkcli_core::threads::ThreadEvent::new(
                            &card_for_sink,
                            barkcli_core::threads::ThreadEventKind::AssistantDelta,
                            &provider_for_sink,
                            text.clone(),
                            None,
                        );
                        delta.run_id = Some(turn_for_sink.clone());
                        delta.turn_id = Some(turn_for_sink.clone());
                        let _ = tx_for_sink.send(delta);
                    }
                } else {
                    if let Ok(mut buffer) = buffer_for_sink.lock() {
                        buffer.clear();
                    }
                    final_for_sink.store(true, Ordering::SeqCst);
                    let (visible, request) = barkcli_core::runtime::question::extract(text);
                    if !visible.trim().is_empty() {
                        let mut event = barkcli_core::threads::ThreadEvent::new(
                            &card_for_sink,
                            barkcli_core::threads::ThreadEventKind::Assistant,
                            &provider_for_sink,
                            visible,
                            Some(serde_json::json!({ "provider": provider_for_sink, "mode": "ask" })),
                        );
                        event.run_id = Some(turn_for_sink.clone());
                        event.turn_id = Some(turn_for_sink.clone());
                        persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
                    }
                    if let Some(request) = request {
                        let mut event = barkcli_core::threads::ThreadEvent::new(
                            &card_for_sink,
                            barkcli_core::threads::ThreadEventKind::Question,
                            &provider_for_sink,
                            request.summary(),
                            Some(request.payload()),
                        );
                        event.run_id = Some(turn_for_sink.clone());
                        event.turn_id = Some(turn_for_sink.clone());
                        persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
                    }
                }
            }
            barkcli_core::runtime::RuntimeEvent::ToolCall { .. } => {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_for_sink,
                    barkcli_core::threads::ThreadEventKind::ToolCall,
                    &provider_for_sink,
                    event.summary(),
                    serde_json::to_value(&event).ok(),
                );
                event.run_id = Some(turn_for_sink.clone());
                event.turn_id = Some(turn_for_sink.clone());
                persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
            }
            barkcli_core::runtime::RuntimeEvent::ApprovalRequested { .. }
            | barkcli_core::runtime::RuntimeEvent::Question { .. } => {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_for_sink,
                    event.thread_kind(),
                    &provider_for_sink,
                    event.summary(),
                    serde_json::to_value(&event).ok(),
                );
                event.run_id = Some(turn_for_sink.clone());
                event.turn_id = Some(turn_for_sink.clone());
                persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
            }
            barkcli_core::runtime::RuntimeEvent::Failed { message, .. } => {
                failed_for_sink.store(true, Ordering::SeqCst);
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_for_sink,
                    barkcli_core::threads::ThreadEventKind::RunFailed,
                    &provider_for_sink,
                    message.clone(),
                    serde_json::to_value(&event).ok(),
                );
                event.run_id = Some(turn_for_sink.clone());
                event.turn_id = Some(turn_for_sink.clone());
                persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
            }
            barkcli_core::runtime::RuntimeEvent::Interrupted => {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_for_sink,
                    barkcli_core::threads::ThreadEventKind::RunInterrupted,
                    &provider_for_sink,
                    "Reply stopped.",
                    None,
                );
                event.run_id = Some(turn_for_sink.clone());
                event.turn_id = Some(turn_for_sink.clone());
                persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
            }
            barkcli_core::runtime::RuntimeEvent::Usage { .. } => {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_for_sink,
                    barkcli_core::threads::ThreadEventKind::Usage,
                    &provider_for_sink,
                    event.summary(),
                    serde_json::to_value(&event).ok(),
                );
                event.run_id = Some(turn_for_sink.clone());
                event.turn_id = Some(turn_for_sink.clone());
                persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
            }
            barkcli_core::runtime::RuntimeEvent::Log { level, message } => {
                if level == "stderr" || message.to_lowercase().contains("error") {
                    let mut event = barkcli_core::threads::ThreadEvent::new(
                        &card_for_sink,
                        barkcli_core::threads::ThreadEventKind::Log,
                        &provider_for_sink,
                        message.clone(),
                        Some(serde_json::json!({ "level": level })),
                    );
                    event.run_id = Some(turn_for_sink.clone());
                    event.turn_id = Some(turn_for_sink.clone());
                    persist_chat_event_at(&threads_dir_for_sink, &card_for_sink, &tx_for_sink, &event);
                }
            }
            barkcli_core::runtime::RuntimeEvent::Session { id } => {
                if let Ok(mut saved) = session_for_sink.lock() {
                    saved.session_id = id.clone();
                    saved.provider = provider_for_sink.clone();
                    saved.model = model_for_sink.clone();
                    let _ = barkcli_core::runtime::chat::write_session(&card_for_sink, &saved);
                }
            }
            _ => {}
        }
    });

    let handle = adapter
        .start(prepared.start.clone(), sink)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let pid = handle.pid();

    let start_ev = {
        let mut event = barkcli_core::threads::ThreadEvent::new(
            &card_id,
            barkcli_core::threads::ThreadEventKind::RunStarted,
            &provider,
            format!("{} is reading the project…", status.name),
            Some(serde_json::json!({ "mode": "ask" })),
        );
        event.run_id = Some(turn_id.clone());
        event.turn_id = Some(turn_id.clone());
        event
    };
    persist_chat_event_at(&threads_dir, &card_id, &state.thread_tx, &start_ev);

    state
        .chat
        .lock()
        .map_err(|_| ServerError::internal("chat state is poisoned"))?
        .insert(
            card_id.clone(),
            ChatRuntime {
                pid,
                turn_id: turn_id.clone(),
                provider: provider.clone(),
            },
        );

    let chat_state = state.chat.clone();
    let tx_done = state.thread_tx.clone();
    let card_done = card_id.clone();
    let turn_done = turn_id.clone();
    let provider_done = provider.clone();
    let buffer_done = buffer.clone();
    let final_done = final_seen.clone();
    let threads_dir_done = threads_dir.clone();
    std::thread::spawn(move || {
        let outcome = handle.wait();
        if !final_done.load(Ordering::SeqCst) {
            let text = buffer_done
                .lock()
                .map(|buffer| buffer.clone())
                .unwrap_or_default();
            if !text.trim().is_empty() {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_done,
                    barkcli_core::threads::ThreadEventKind::Assistant,
                    &provider_done,
                    text,
                    Some(serde_json::json!({ "provider": provider_done, "mode": "ask" })),
                );
                event.run_id = Some(turn_done.clone());
                event.turn_id = Some(turn_done.clone());
                persist_chat_event_at(&threads_dir_done, &card_done, &tx_done, &event);
            }
        }
        if let Err(error) = outcome {
            if !failed_seen.load(Ordering::SeqCst) {
                let mut event = barkcli_core::threads::ThreadEvent::new(
                    &card_done,
                    barkcli_core::threads::ThreadEventKind::RunFailed,
                    &provider_done,
                    error.to_string(),
                    None,
                );
                event.run_id = Some(turn_done.clone());
                event.turn_id = Some(turn_done.clone());
                persist_chat_event_at(&threads_dir_done, &card_done, &tx_done, &event);
            }
        }
        let mut done = barkcli_core::threads::ThreadEvent::new(
            &card_done,
            barkcli_core::threads::ThreadEventKind::Custom("chat_done".into()),
            "barkcli",
            "",
            Some(serde_json::json!({ "turn_id": turn_done })),
        );
        done.run_id = Some(turn_done.clone());
        done.turn_id = Some(turn_done);
        persist_chat_event_at(&threads_dir_done, &card_done, &tx_done, &done);
        if let Ok(mut chat) = chat_state.lock() {
            chat.remove(&card_done);
        }
    });

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "turn_id": turn_id,
        "provider": provider,
        "board": board_name,
        "mode": "ask",
    })))
}

pub(crate) async fn stop_chat_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let runtime = state
        .chat
        .lock()
        .map_err(|_| ServerError::internal("chat state is poisoned"))?
        .get(&card_id)
        .cloned();
    let Some(runtime) = runtime else {
        return Err(ServerError::bad("no active chat on this thread"));
    };
    if let Some(pid) = runtime.pid {
        let _ = std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status();
    }
    Ok(Json(serde_json::json!({
        "ok": true,
        "turn_id": runtime.turn_id,
        "provider": runtime.provider,
    })))
}
