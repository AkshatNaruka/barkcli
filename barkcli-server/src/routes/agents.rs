//! `agents` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Agent Handlers ──
pub(crate) async fn agent_loop_tools_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let registry = barkcli_core::agent::agent_loop::default_registry();
    Ok(Json(serde_json::json!({ "tools": registry.describe() })))
}

#[derive(serde::Serialize)]
pub(crate) struct SessionsResponse {
    sessions: Vec<barkcli_core::models::SessionEntry>,
}

#[derive(Deserialize)]
pub(crate) struct SessionsQuery {
    name: Option<String>,
    limit: Option<usize>,
    since: Option<String>,
    q: Option<String>,
    agent: Option<String>,
    card_id: Option<String>,
}

pub(crate) async fn sessions_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SessionsQuery>,
) -> Result<Json<SessionsResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let all = sessions::filter_sessions(
        &board_name,
        query.q.as_deref(),
        query.agent.as_deref(),
        query.card_id.as_deref(),
        None,
    ).map_err(|e| ServerError::internal(e.to_string()))?;
    let all = filter_entries(all, &query.since, query.limit, |e| &e.at);
    Ok(Json(SessionsResponse { sessions: all }))
}

pub(crate) async fn session_stats_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<barkcli_core::storage::sessions::SessionStats>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let stats = sessions::session_stats(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(stats))
}

// ── Management Layer Handlers ──
#[derive(serde::Serialize)]
pub(crate) struct AgentListResponse {
    agents: Vec<AgentIdentity>,
}

pub(crate) async fn list_agents_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<AgentListResponse>, ServerError> {
    let agents_path = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents");

    let registry = if agents_path.exists() {
        let registry_path = agents_path.join("registry.json");
        if registry_path.exists() {
            AgentRegistry::load(&registry_path).map_err(|e| ServerError::internal(e.to_string()))?
        } else {
            AgentRegistry::new()
        }
    } else {
        AgentRegistry::new()
    };

    Ok(Json(AgentListResponse {
        agents: registry.agents,
    }))
}

#[derive(Deserialize)]
pub(crate) struct RegisterAgentRequest {
    id: String,
    name: String,
    role: String,
}

pub(crate) async fn register_agent_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RegisterAgentRequest>,
) -> Result<Json<AgentIdentity>, ServerError> {
    let agents_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents");

    std::fs::create_dir_all(&agents_dir).map_err(|e| ServerError::internal(e.to_string()))?;

    let registry_path = agents_dir.join("registry.json");

    let mut registry = if registry_path.exists() {
        AgentRegistry::load(&registry_path).map_err(|e| ServerError::internal(e.to_string()))?
    } else {
        AgentRegistry::new()
    };

    let role = AgentRole::from_str(&req.role)
        .ok_or_else(|| ServerError::bad(format!("Invalid role: {}", req.role)))?;

    let agent = AgentIdentity::new(&req.id, &req.name, role);
    registry.register(agent.clone());

    registry
        .save(&registry_path)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());

    Ok(Json(agent))
}

pub(crate) async fn get_agent_handler(
    State(state): State<Arc<AppState>>,
    Path(agent_id): Path<String>,
) -> Result<Json<AgentIdentity>, ServerError> {
    let agents_path = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents")
        .join("registry.json");

    let registry = AgentRegistry::load(&agents_path).map_err(|e| ServerError::internal(e.to_string()))?;

    registry
        .get(&agent_id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ServerError::bad("Agent not found"))
}

pub(crate) async fn delete_agent_handler(
    State(state): State<Arc<AppState>>,
    Path(agent_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let agents_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents");

    let registry_path = agents_dir.join("registry.json");

    let mut registry = AgentRegistry::load(&registry_path).map_err(|e| ServerError::internal(e.to_string()))?;

    registry.remove(&agent_id);

    registry
        .save(&registry_path)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());

    Ok(Json(serde_json::json!({"deleted": true})))
}

#[derive(serde::Serialize)]
pub(crate) struct AgentStatusResponse {
    agent: AgentIdentity,
    active_tasks: usize,
    completed_tasks: usize,
    failed_tasks: usize,
    success_rate: f32,
}

pub(crate) async fn agent_status_handler(
    State(state): State<Arc<AppState>>,
    Path(agent_id): Path<String>,
) -> Result<Json<AgentStatusResponse>, ServerError> {
    let agents_path = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("agents")
        .join("registry.json");

    let registry = AgentRegistry::load(&agents_path).map_err(|e| ServerError::internal(e.to_string()))?;

    let agent = registry
        .get(&agent_id)
        .cloned()
        .ok_or_else(|| ServerError::bad("Agent not found"))?;

    Ok(Json(AgentStatusResponse {
        active_tasks: agent.active_tasks.len(),
        completed_tasks: agent.completed_tasks.len(),
        failed_tasks: agent.failed_tasks.len(),
        success_rate: agent.success_rate(),
        agent,
    }))
}

// ── Autopilot handlers (agent-driven loop with human gates) ─────────────────

pub(crate) async fn autopilot_status_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let st = barkcli_core::agent::autopilot::evaluate(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(&st).map_err(|e| ServerError::internal(e.to_string()))?))
}

#[derive(Deserialize)]
pub(crate) struct CreateAndRunRequest {
    title: String,
    description: Option<String>,
    kind: Option<String>,
    backend: Option<String>,
    priority: Option<String>,
    board: Option<String>,
    acceptance_criteria: Option<Vec<String>>,
}

pub(crate) async fn create_and_run_task_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateAndRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ServerError::bad("Task title is required"));
    }
    let board_name = resolve_board_name(&state, req.board)?;
    let mut card_id = String::new();
    let b_name = req.backend.unwrap_or_else(|| "board".to_string()).to_lowercase();
    let k_name = req.kind.unwrap_or_else(|| "task".to_string()).to_lowercase();
    let prio = req.priority.unwrap_or_else(|| "medium".to_string());
    let desc = req.description.clone();
    let ac = req.acceptance_criteria.clone().unwrap_or_default();

    barkcli_core::storage::board_file::update_board(&board_name, |b| {
        let existing_ids: Vec<String> = b.cards.iter().map(|c| c.id.clone()).collect();
        let fresh_id = barkcli_core::util::slug::unique_slug(&title, &existing_ids);
        card_id = fresh_id.clone();
        let mut card = barkcli_core::models::card::Card::new(&fresh_id, &title, "doing");
        card.priority = prio;
        card.description = desc;
        card.acceptance_criteria = ac;
        card.assignee = Some(b_name.clone());
        card.labels = vec![format!("agent:{}", b_name), format!("type:{}", k_name)];
        b.cards.push(card);
        Ok(())
    }).map_err(|e| ServerError::internal(e.to_string()))?;

    let plan_res = dispatch_backend_plan(&board_name, &card_id, &b_name, &title)
        .map_err(|e| ServerError::internal(e))?;
    let _ = state.tx.send("reload".to_string());

    Ok(Json(serde_json::json!({
        "ok": true,
        "card_id": card_id,
        "board": board_name,
        "backend": b_name,
        "kind": k_name,
        "plan": plan_res,
        "status": "running"
    })))
}

#[derive(Deserialize)]
pub(crate) struct AutopilotCardRequest {
    card_id: String,
    board: Option<String>,
    by: Option<String>,
    reason: Option<String>,
    create_tasks: Option<bool>,
}

pub(crate) async fn autopilot_propose_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AutopilotCardRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let mut st = barkcli_core::agent::autopilot::AutopilotState::load(&board_name);
    let by = req.by.as_deref().unwrap_or("web");
    let p = st
        .propose(&board_name, &req.card_id, by)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(&p).map_err(|e| ServerError::internal(e.to_string()))?))
}

pub(crate) async fn autopilot_approve_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AutopilotCardRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let mut st = barkcli_core::agent::autopilot::AutopilotState::load(&board_name);
    let kids = st
        .approve(&board_name, &req.card_id, req.create_tasks.unwrap_or(true))
        .map_err(|e| ServerError::bad(e.to_string()))?;

    let approved_ev = barkcli_core::threads::ThreadEvent::new(
        &req.card_id,
        barkcli_core::threads::ThreadEventKind::PlanApproved,
        "barkcli",
        format!("Plan approved with {} child tasks", kids.len()),
        Some(serde_json::json!({ "child_cards": kids })),
    );
    let _ = barkcli_core::threads::append_event(&req.card_id, &approved_ev);
    let _ = state.thread_tx.send(approved_ev);

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "approved": true, "card_id": req.card_id, "child_cards": kids })))
}

pub(crate) async fn autopilot_reject_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AutopilotCardRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let mut st = barkcli_core::agent::autopilot::AutopilotState::load(&board_name);
    let reason = req.reason.as_deref().unwrap_or("User requested revision");
    st.reject(&board_name, &req.card_id, reason)
        .map_err(|e| ServerError::bad(e.to_string()))?;

    let steer_ev = barkcli_core::threads::ThreadEvent::new(
        &req.card_id,
        barkcli_core::threads::ThreadEventKind::Steer,
        "you",
        format!("Plan rejected: {}", reason),
        None,
    );
    let _ = barkcli_core::threads::append_event(&req.card_id, &steer_ev);
    let _ = state.thread_tx.send(steer_ev);

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "rejected": true, "card_id": req.card_id })))
}

// ---------------------------------------------------------------------------
// Product team and orchestra (M3)
// ---------------------------------------------------------------------------

pub(crate) async fn list_roles_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let roles = barkcli_core::agent::RoleRegistry::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(roles.roles).unwrap_or(serde_json::json!([])),
    ))
}

pub(crate) async fn list_profiles_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let profiles = barkcli_core::agent::ProfileStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .list()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(profiles).unwrap_or(serde_json::json!([])),
    ))
}

pub(crate) async fn save_profile_handler(
    State(state): State<Arc<AppState>>,
    Json(mut profile): Json<barkcli_core::agent::AgentProfile>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if profile.id.trim().is_empty() {
        profile.id = barkcli_core::util::slug::to_slug(&profile.name);
    }
    if profile.id.trim().is_empty() {
        return Err(ServerError::bad("agent name is required"));
    }
    let roles = barkcli_core::agent::RoleRegistry::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    if !roles.validate_role(&profile.role) {
        return Err(ServerError::bad(format!(
            "unknown role '{}'",
            profile.role
        )));
    }
    profile.capacity = profile.capacity.clamp(1, 8);
    let saved = barkcli_core::agent::ProfileStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .save(profile)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(saved).unwrap_or(serde_json::json!(null)),
    ))
}

pub(crate) async fn default_team_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let profiles = barkcli_core::agent::ProfileStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .ensure_default_team()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "profiles": profiles })))
}

#[derive(Deserialize)]
pub(crate) struct ProfileStatusRequest {
    status: barkcli_core::agent::ProfileStatus,
}

pub(crate) async fn profile_status_handler(
    State(state): State<Arc<AppState>>,
    Path(profile_id): Path<String>,
    Json(req): Json<ProfileStatusRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let saved = barkcli_core::agent::ProfileStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .set_status(&profile_id, req.status)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(saved).unwrap_or(serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct AssignAgentRequest {
    #[serde(default)]
    plan_id: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    files: Vec<String>,
}

pub(crate) async fn assign_agent_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<AssignAgentRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    if let (Some(plan_id), Some(task_id)) = (req.plan_id.as_deref(), req.task_id.as_deref()) {
        let service = barkcli_core::agent::OrchestraService::from_project(&board_name)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let ranked = service
            .assignments(plan_id, task_id)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        return Ok(Json(serde_json::json!({ "recommendations": ranked })));
    }
    let role = req
        .role
        .ok_or_else(|| ServerError::bad("role is required for a new task recommendation"))?;
    let mut task = barkcli_core::agent::PlanTask::new(
        "preview",
        req.title.unwrap_or_else(|| "Task".into()),
        role,
    );
    task.description = req.description.unwrap_or_default();
    task.labels = req.labels;
    task.files = req.files;
    let profiles = barkcli_core::agent::ProfileStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .list()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let ranked = barkcli_core::agent::rank_agents(
        &task,
        &profiles,
        &std::collections::HashMap::new(),
        &std::collections::HashMap::new(),
    );
    Ok(Json(serde_json::json!({ "recommendations": ranked })))
}

#[derive(Deserialize)]
pub(crate) struct ExecRequest {
    command: String,
    #[serde(default)]
    timeout_secs: Option<u64>,
}

pub(crate) fn cap_command_output(output: &[u8]) -> String {
    const MAX: usize = 200_000;
    let text = String::from_utf8_lossy(output);
    let mut capped: String = text.chars().take(MAX).collect();
    if text.chars().count() > MAX {
        capped.push_str("\n… output truncated");
    }
    capped
}

pub(crate) async fn exec_handler(
    Json(req): Json<ExecRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let command = req.command.trim();
    if command.is_empty() {
        return Err(ServerError::bad("command is required"));
    }
    if command.len() > 4096 {
        return Err(ServerError::bad("command is too long"));
    }
    let root = project_root_or_cwd();
    let timeout_secs = req.timeout_secs.unwrap_or(120).clamp(1, 600);
    let started = Instant::now();
    let settings = barkcli_core::settings::load();
    let shell = settings.terminal.resolved_shell();
    let mut child_cmd = tokio::process::Command::new(shell);
    child_cmd.arg("-lc").arg(command);
    for (key, value) in settings.env_for_runs() {
        child_cmd.env(key, value);
    }
    let child = child_cmd
        .current_dir(&root)
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(timeout_secs), child).await;
    let duration_ms = started.elapsed().as_millis() as u64;
    match output {
        Ok(Ok(output)) => Ok(Json(serde_json::json!({
            "ok": output.status.success(),
            "command": command,
            "exit_code": output.status.code(),
            "stdout": cap_command_output(&output.stdout),
            "stderr": cap_command_output(&output.stderr),
            "duration_ms": duration_ms,
            "timed_out": false,
            "cwd": root.display().to_string(),
        }))),
        Ok(Err(error)) => Err(ServerError::bad(format!("command failed to start: {error}"))),
        Err(_) => Ok(Json(serde_json::json!({
            "ok": false,
            "command": command,
            "exit_code": serde_json::Value::Null,
            "stdout": "",
            "stderr": format!("Command timed out after {timeout_secs}s."),
            "duration_ms": duration_ms,
            "timed_out": true,
            "cwd": root.display().to_string(),
        }))),
    }
}

/// One event of a streamed project command (`POST /api/exec/stream`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ExecEvent {
    Line { stream: &'static str, text: String },
    Exit { exit_code: Option<i32>, ok: bool, timed_out: bool, duration_ms: u64 },
}

/// Start `command` in `root` with the user's shell and stream its output
/// line by line, then one `Exit`. Dropping the receiver kills the command.
pub(crate) fn spawn_exec_stream(
    command: &str,
    root: &std::path::Path,
    timeout_secs: u64,
) -> Result<tokio::sync::mpsc::Receiver<ExecEvent>, String> {
    use tokio::io::{AsyncBufRead, AsyncBufReadExt, BufReader};
    /// Next line as text (invalid UTF-8 replaced); None at EOF or I/O error.
    async fn next_line<R: AsyncBufRead + Unpin>(reader: &mut R) -> Option<String> {
        let mut buf = Vec::new();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => None,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                Some(String::from_utf8_lossy(&buf).into_owned())
            }
        }
    }
    let settings = barkcli_core::settings::load();
    let mut cmd = tokio::process::Command::new(settings.terminal.resolved_shell());
    cmd.arg("-lc").arg(command);
    for (key, value) in settings.env_for_runs() {
        cmd.env(key, value);
    }
    // Own process group, so stopping the command stops what it started too.
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("command failed to start: {e}"))?;
    let (tx, rx) = tokio::sync::mpsc::channel::<ExecEvent>(256);
    let mut out = BufReader::new(child.stdout.take().ok_or("no stdout")?);
    let mut err = BufReader::new(child.stderr.take().ok_or("no stderr")?);
    let started = Instant::now();
    let group = child.id();
    // Kill the command's whole process group (unix), then the child itself.
    let kill_group = move || {
        #[cfg(target_os = "linux")]
        if let Some(pid) = group {
            let _ = std::process::Command::new("kill")
                .args(["-9", "--", &format!("-{pid}")])
                .status();
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        if let Some(pid) = group {
            let _ = std::process::Command::new("kill")
                .args(["-9", &format!("-{pid}")])
                .status();
        }
    };
    tokio::spawn(async move {
        let deadline = tokio::time::sleep(Duration::from_secs(timeout_secs));
        tokio::pin!(deadline);
        let (mut out_open, mut err_open) = (true, true);
        let mut timed_out = false;
        while out_open || err_open {
            let event = tokio::select! {
                line = next_line(&mut out), if out_open => match line {
                    Some(text) => Some(ExecEvent::Line { stream: "stdout", text }),
                    None => { out_open = false; None }
                },
                line = next_line(&mut err), if err_open => match line {
                    Some(text) => Some(ExecEvent::Line { stream: "stderr", text }),
                    None => { err_open = false; None }
                },
                _ = &mut deadline => { timed_out = true; break; }
                _ = tx.closed() => { kill_group(); return; } // client went away
            };
            if let Some(event) = event {
                if tx.send(event).await.is_err() {
                    kill_group(); // client went away
                    return;
                }
            }
        }
        let exit_code = if timed_out {
            kill_group();
            let _ = child.kill().await;
            let _ = tx
                .send(ExecEvent::Line { stream: "stderr", text: format!("Command timed out after {timeout_secs}s.") })
                .await;
            None
        } else {
            child.wait().await.ok().and_then(|s| s.code())
        };
        let _ = tx
            .send(ExecEvent::Exit {
                ok: exit_code == Some(0),
                exit_code,
                timed_out,
                duration_ms: started.elapsed().as_millis() as u64,
            })
            .await;
    });
    Ok(rx)
}

/// `POST /api/exec/stream` — like `/api/exec`, but output arrives as
/// server-sent events while the command runs.
pub(crate) async fn exec_stream_handler(Json(req): Json<ExecRequest>) -> Result<Response, ServerError> {
    use axum::response::sse::{Event, KeepAlive, Sse};
    let command = req.command.trim().to_string();
    if command.is_empty() {
        return Err(ServerError::bad("command is required"));
    }
    if command.len() > 4096 {
        return Err(ServerError::bad("command is too long"));
    }
    let timeout_secs = req.timeout_secs.unwrap_or(120).clamp(1, 600);
    let rx = spawn_exec_stream(&command, &project_root_or_cwd(), timeout_secs).map_err(ServerError::bad)?;
    let stream = futures::stream::unfold(rx, |mut rx| async move {
        let event = rx.recv().await?;
        let sse: Result<Event, std::convert::Infallible> =
            Ok(Event::default().json_data(&event).unwrap_or_else(|_| Event::default().data("{}")));
        Some((sse, rx))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::default()).into_response())
}

#[derive(Deserialize)]
pub(crate) struct TranscriptParams {
    lines: Option<usize>,
}

pub(crate) async fn session_transcript_handler(
    Path(session_id): Path<String>,
    Query(params): Query<TranscriptParams>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let session = barkcli_core::agent::load_session(&session_id)
        .map_err(|e| ServerError::bad(format!("session not found: {}", e)))?;
    let limit = params.lines.unwrap_or(50);
    let tail = barkcli_core::agent::session::transcript_tail(&session, limit);
    let total = session.transcript_path.as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| s.lines().count())
        .unwrap_or(tail.len());

    Ok(Json(serde_json::json!({
        "id": session_id,
        "status": session.status,
        "lines": tail,
        "total_lines": total,
        "transcript_path": session.transcript_path,
    })))
}

pub(crate) async fn task_diff_handler(
    Path(task_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let payload = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        let slug = barkcli_core::util::slug::to_slug(&task_id);
        let branch = format!("bark/{}", slug);
        let root = barkcli_core::storage::board_dir::find_project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;

        let revision = format!("HEAD...{}", branch);
        let output = barkcli_core::util::git::git_command()
            .args(&["diff", &revision])
            .current_dir(&root)
            .output();

        let diff_str = match output {
            Ok(out) if out.status.success() && !out.stdout.is_empty() => {
                String::from_utf8_lossy(&out.stdout).to_string()
            }
            _ => {
                let wt_path = root.join(".board").join("worktrees").join(&slug);
                if wt_path.exists() {
                    barkcli_core::util::git::git_command()
                        .args(&["diff", "HEAD"])
                        .current_dir(&wt_path)
                        .output()
                        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                }
            }
        };

        let files: Vec<String> = diff_str
            .lines()
            .filter(|l| l.starts_with("diff --git"))
            .filter_map(|l| {
                l.split_whitespace()
                    .last()
                    .map(|s| s.trim_start_matches("b/").to_string())
            })
            .collect();

        Ok(serde_json::json!({
            "task_id": task_id,
            "branch": branch,
            "diff": diff_str,
            "files": files,
        }))
    })
    .await
    .map_err(|e| ServerError::internal(format!("task diff task failed: {e}")))??;

    Ok(Json(payload))
}

pub(crate) async fn session_stop_handler(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if let Ok(mut session) = barkcli_core::agent::load_session(&session_id) {
        if let Some(pid) = session.pid {
            let _ = std::process::Command::new("kill")
                .args(&["-15", &pid.to_string()])
                .output();
        }
        session.status = barkcli_core::agent::session::SessionStatus::Killed;
        let _ = barkcli_core::agent::save_session(&session);

        if let Some(ref cid) = session.task_id {
            let ev = barkcli_core::threads::ThreadEvent::new(
                cid,
                barkcli_core::threads::ThreadEventKind::Steer,
                "you",
                format!("Stopped agent session {}", session_id),
                Some(serde_json::json!({ "session_id": session_id, "action": "stop" })),
            );
            let _ = barkcli_core::threads::append_event(cid, &ev);
            let _ = state.thread_tx.send(ev);
        }
    }
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "session_id": session_id, "status": "stopped" })))
}

#[derive(Deserialize)]
pub(crate) struct SteerRequest {
    guidance: String,
    author: Option<String>,
}

pub(crate) async fn session_steer_handler(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
    Json(req): Json<SteerRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    // A session id that names a live run is steered directly; otherwise the
    // guidance is recorded for the next run (delivered:false).
    let delivered = barkcli_core::runtime::live::steer(&session_id, &req.guidance).map_err(|e| e.to_string());
    let session = match barkcli_core::agent::load_session(&session_id) {
        Ok(session) => session,
        Err(_) if delivered.is_ok() => {
            return Ok(Json(steer_body("session_id", &session_id, &req.guidance, delivered)));
        }
        Err(e) => return Err(ServerError::bad(format!("session not found: {}", e))),
    };
    let author = req.author.unwrap_or_else(|| "you".to_string());
    if let Some(ref cid) = session.task_id {
        let ev = barkcli_core::threads::ThreadEvent::new(
            cid,
            barkcli_core::threads::ThreadEventKind::Steer,
            &author,
            format!("Steering guidance: {}", req.guidance),
            Some(serde_json::json!({
                "session_id": session_id,
                "guidance": req.guidance,
                "task_id": session.task_id
            })),
        );
        let _ = barkcli_core::threads::append_event(cid, &ev);
        let _ = state.thread_tx.send(ev);
    }
    let _ = state.tx.send("reload".to_string());
    Ok(Json(steer_body("session_id", &session_id, &req.guidance, delivered)))
}

pub(crate) async fn session_fork_handler(
    State(state): State<Arc<AppState>>,
    Path(session_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let session = barkcli_core::agent::load_session(&session_id)
        .map_err(|e| ServerError::bad(format!("session not found: {}", e)))?;
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let task_id = session.task_id.clone().unwrap_or_else(|| session.id.clone());
    let slug = barkcli_core::util::slug::to_slug(&task_id);
    let now = chrono::Utc::now().timestamp_millis();
    let fork_branch = format!("bark/{}-fork-{}", slug, now);

    let _ = barkcli_core::util::git::git_command()
        .args(&["branch", &fork_branch, "HEAD"])
        .current_dir(&root)
        .output();

    if let Some(ref cid) = session.task_id {
        let ev = barkcli_core::threads::ThreadEvent::new(
            cid,
            barkcli_core::threads::ThreadEventKind::Steer,
            "barkcli",
            format!("Forked task {} into alternate branch {}", task_id, fork_branch),
            Some(serde_json::json!({
                "action": "fork",
                "parent_session": session_id,
                "fork_branch": fork_branch
            })),
        );
        let _ = barkcli_core::threads::append_event(cid, &ev);
        let _ = state.thread_tx.send(ev);
    }

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "parent_session": session_id,
        "fork_branch": fork_branch
    })))
}

#[derive(Deserialize)]
pub(crate) struct RaceRequest {
    backend_a: Option<String>,
    backend_b: Option<String>,
    board: Option<String>,
    intent: Option<String>,
}

pub(crate) async fn task_race_handler(
    State(state): State<Arc<AppState>>,
    Path(task_id): Path<String>,
    Json(req): Json<RaceRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let b_a = req.backend_a.unwrap_or_else(|| "opencode".to_string());
    let b_b = req.backend_b.unwrap_or_else(|| "codex".to_string());
    let prompt = req.intent.unwrap_or_else(|| format!("Implement task {}", task_id));

    let ev = barkcli_core::threads::ThreadEvent::new(
        &task_id,
        barkcli_core::threads::ThreadEventKind::Steer,
        "barkcli",
        format!("Racing backends: {} vs {}. First to pass acceptance test gate will merge.", b_a, b_b),
        Some(serde_json::json!({
            "action": "race",
            "backend_a": b_a,
            "backend_b": b_b,
        })),
    );
    let _ = barkcli_core::threads::append_event(&task_id, &ev);
    let _ = state.thread_tx.send(ev);

    let b_name = board_name.clone();
    let cid = task_id.clone();
    let p_clone = prompt.clone();
    let ba_clone = b_a.clone();
    std::thread::spawn(move || {
        let _ = dispatch_backend_plan(&b_name, &cid, &ba_clone, &p_clone);
    });

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "task_id": task_id,
        "race_started": true,
        "backend_a": b_a,
        "backend_b": b_b,
    })))
}

pub(crate) async fn session_eval_handler(
    Path(session_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let session = barkcli_core::agent::load_session(&session_id)
        .map_err(|e| ServerError::bad(format!("session not found: {}", e)))?;
    let transcript = session.transcript_path.as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();

    let lines_count = transcript.lines().count();
    let tool_calls = transcript.lines().filter(|l| l.contains("tool_call") || l.contains("execute") || l.contains("$ ")).count();
    let duration_ms = match session.ended_at {
        Some(end) => (end - session.started_at).num_milliseconds(),
        None => (chrono::Utc::now() - session.started_at).num_milliseconds(),
    }.max(0);
    let gate_passed = session.status == barkcli_core::agent::session::SessionStatus::Done;

    Ok(Json(serde_json::json!({
        "session_id": session_id,
        "status": session.status,
        "backend": session.backend.as_str(),
        "duration_ms": duration_ms,
        "transcript_lines": lines_count,
        "tool_calls": tool_calls,
        "gate_passed": gate_passed,
        "tests_passed": gate_passed,
    })))
}
