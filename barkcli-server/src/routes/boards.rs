//! `boards` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

pub(crate) async fn hooks_status_handler() -> Json<serde_json::Value> {
    let root = project_root_or_cwd();
    Json(serde_json::to_value(hooks::status_for_root(&root)).unwrap_or_else(|_| serde_json::json!({})))
}

#[derive(Deserialize, Default)]
pub(crate) struct HooksInstallRequest {
    #[serde(default)]
    agents: Vec<String>,
}

pub(crate) async fn install_hooks_handler(
    Json(req): Json<HooksInstallRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = project_root_or_cwd();
    let agents = if req.agents.is_empty() {
        vec!["opencode".to_string(), "claude-code".to_string()]
    } else {
        req.agents
    };
    hooks::install_for_root(&root, &agents).map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "status": hooks::status_for_root(&root),
    })))
}

#[derive(serde::Serialize)]
pub(crate) struct BoardListResponse { boards: Vec<String> }

pub(crate) async fn list_boards_handler() -> Result<Json<BoardListResponse>, ServerError> {
    let boards = list_board_files().map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(BoardListResponse { boards }))
}

#[derive(serde::Serialize)]
pub(crate) struct BoardResponse { yaml: String }

pub(crate) async fn get_board_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<BoardResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board = read_board(&board_name).map_err(|e| ServerError::internal(format!("read: {}", e)))?;
    let yaml = serde_yaml::to_string(&board).map_err(|e| ServerError::internal(format!("serialize: {}", e)))?;
    Ok(Json(BoardResponse { yaml }))
}

#[derive(Deserialize)]
pub(crate) struct SaveRequest { yaml: String, name: Option<String> }

pub(crate) async fn save_board_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SaveRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let explicit = req.name.or(state.board_name.clone());
    let name = match explicit {
        Some(n) if !n.is_empty() => sanitize_name(&n)?,
        _ => {
            let boards = list_board_files().map_err(|e| ServerError::internal(e.to_string()))?;
            boards
                .first()
                .cloned()
                .ok_or_else(|| ServerError::bad("No boards found."))?
        }
    };

    // Validate that the payload is a well-formed board before touching disk.
    let board: Board = serde_yaml::from_str(&req.yaml)
        .map_err(|e| ServerError::bad(format!("invalid board YAML: {}", e)))?;
    if board.columns.is_empty() {
        return Err(ServerError::bad("invalid board YAML: at least one column required"));
    }
    // A stale client must never be able to erase a populated board with an
    // empty card list. Deleting the final card (existing len == 1) stays legal.
    if board.cards.is_empty() {
        if let Ok(existing) = read_board(&name) {
            if existing.cards.len() > 1 {
                return Err(ServerError::bad(format!(
                    "refusing to overwrite {} cards with an empty board",
                    existing.cards.len()
                )));
            }
        }
    }

    let path = board_file::board_path(&name).map_err(|e| ServerError::internal(format!("path: {}", e)))?;
    let tmp = path.with_extension("board.tmp");
    std::fs::write(&tmp, &req.yaml).map_err(|e| ServerError::internal(format!("write: {}", e)))?;
    std::fs::rename(&tmp, &path).map_err(|e| ServerError::internal(format!("commit: {}", e)))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true, "name": name})))
}

#[derive(serde::Serialize)]
pub(crate) struct SprintsResponse { sprints: Vec<Sprint> }

#[derive(serde::Serialize)]
pub(crate) struct MilestonesResponse {
    milestones: Vec<barkcli_core::models::Milestone>,
}

pub(crate) async fn milestones_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<MilestonesResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let milestones = milestones::read_milestones(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(MilestonesResponse { milestones }))
}

#[derive(Deserialize)]
pub(crate) struct MilestoneCreateRequest {
    title: String,
    target_date: Option<String>,
    sort_order: Option<i32>,
    description: Option<String>,
}

pub(crate) async fn create_milestone_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<MilestoneCreateRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.title.trim().is_empty() {
        return Err(ServerError::bad("title is required"));
    }
    let board_name = resolve_board_name(&state, query.name)?;
    let mut m = barkcli_core::models::Milestone::new("", req.title.clone());
    m.target_date = req.target_date;
    m.description = req.description;
    m.sort_order = req.sort_order.unwrap_or(0);
    milestones::upsert_milestone(&board_name, m).map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct MilestoneUpdateRequest {
    status: Option<String>,
    target_date: Option<String>,
    sort_order: Option<i32>,
}

pub(crate) async fn update_milestone_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<MilestoneUpdateRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut m = milestones::get_milestone(&board_name, &id).map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad("milestone not found"))?;
    if let Some(s) = req.status {
        m.status = barkcli_core::models::MilestoneStatus::parse(&s).unwrap_or(m.status);
    }
    if req.target_date.is_some() {
        m.target_date = req.target_date;
    }
    if let Some(o) = req.sort_order {
        m.sort_order = o;
    }
    milestones::upsert_milestone(&board_name, m).map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub(crate) async fn delete_milestone_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let removed = milestones::remove_milestone(&board_name, &id).map_err(|e| ServerError::internal(e.to_string()))?;
    if !removed {
        return Err(ServerError::bad("milestone not found"));
    }
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct AssignCardRequest {
    card_id: String,
    remove: Option<bool>,
}

pub(crate) async fn assign_milestone_card_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<AssignCardRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let assign = !req.remove.unwrap_or(false);
    let changed = milestones::assign_card(&board_name, &id, &req.card_id, assign).map_err(|e| ServerError::internal(e.to_string()))?;
    // Keep card.milestone_id in sync.
    let _ = barkcli_core::storage::board_file::update_board(&board_name, |board| {
        if let Some(card) = board.cards.iter_mut().find(|c| c.id == req.card_id) {
            card.milestone_id = if assign { Some(id.clone()) } else { None };
            card.touch();
        }
        Ok(())
    });
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "changed": changed })))
}

pub(crate) async fn ship_milestone_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut m = milestones::get_milestone(&board_name, &id).map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad("milestone not found"))?;
    m.status = barkcli_core::models::MilestoneStatus::Shipped;
    milestones::upsert_milestone(&board_name, m).map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true })))
}

pub(crate) async fn roadmap_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let roadmap = milestones::roadmap(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "roadmap": roadmap })))
}

pub(crate) async fn sprints_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<SprintsResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let sprints = sprints::read_sprints(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(SprintsResponse { sprints }))
}

#[derive(Deserialize)]
pub(crate) struct SprintStartRequest {
    name: String,
    start: Option<String>,
    end: Option<String>,
}

pub(crate) async fn start_sprint_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<SprintStartRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.name.is_empty() || req.name.len() > 64 {
        return Err(ServerError::bad("sprint name must be 1-64 chars"));
    }
    let board_name = resolve_board_name(&state, query.name)?;
    let mut board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let today = Local::now().format("%Y-%m-%d").to_string();
    let existing = sprints::read_sprints(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .into_iter()
        .find(|s| s.name == req.name);
    let sprint = Sprint {
        name: req.name.clone(),
        start: Some(req.start.unwrap_or(today)),
        end: req
            .end
            .or_else(|| existing.as_ref().and_then(|s| s.end.clone())),
        created_at: existing.as_ref().map(|s| s.created_at).unwrap_or_else(Utc::now),
    };
    sprints::upsert_sprint(&board_name, sprint).map_err(|e| ServerError::internal(e.to_string()))?;

    let sprint_label = format!("sprint:{}", req.name);
    let mut tagged = 0;
    for card in &mut board.cards {
        if card.column == "todo" || card.column == "doing" {
            if !card.labels.iter().any(|l| l == &sprint_label) {
                card.labels.push(sprint_label.clone());
                tagged += 1;
            }
        }
    }
    let name_for_write = board_name.clone();
    board_file::write_board(&name_for_write, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true, "tagged": tagged, "name": req.name})))
}

#[derive(Deserialize)]
pub(crate) struct SprintEndRequest { name: Option<String> }

pub(crate) async fn end_sprint_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<SprintEndRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let all = sprints::read_sprints(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let today = Local::now().format("%Y-%m-%d").to_string();
    let name = match req.name {
        Some(n) => n,
        None => all
            .iter()
            .filter(|s| s.start.as_deref().map(|st| st <= today.as_str()).unwrap_or(false))
            .filter(|s| s.end.is_none())
            .max_by_key(|s| s.start.clone().unwrap_or_default())
            .map(|s| s.name.clone())
            .ok_or_else(|| ServerError::bad("no active sprint to end"))?,
    };

    let mut board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    let sprint_label = format!("sprint:{}", name);
    let total = board.cards.iter().filter(|c| c.labels.contains(&sprint_label)).count();
    let done = board
        .cards
        .iter()
        .filter(|c| c.labels.contains(&sprint_label) && c.column == "done")
        .count();

    for card in &mut board.cards {
        if card.labels.contains(&sprint_label) && card.column != "done" {
            card.labels.retain(|l| l != &sprint_label);
            card.updated_at = Utc::now();
        }
    }
    board_file::write_board(&board_name, &board).map_err(|e| ServerError::internal(e.to_string()))?;

    if let Ok(mut sprints) = sprints::read_sprints(&board_name) {
        if let Some(s) = sprints.iter_mut().find(|s| s.name == name) {
            if s.end.is_none() {
                s.end = Some(today);
            }
        }
        let _ = sprints::write_sprints(&board_name, &sprints);
    }

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true, "name": name, "total": total, "done": done,
        "pct": if total > 0 { done as f64 / total as f64 * 100.0 } else { 0.0 },
    })))
}

#[derive(serde::Serialize)]
pub(crate) struct HistoryResponse {
    entries: Vec<barkcli_core::storage::history::HistoryEntry>,
}

#[derive(Deserialize)]
pub(crate) struct CardQuery {
    name: Option<String>,
    card: Option<String>,
    limit: Option<usize>,
    since: Option<String>,
}

pub(crate) async fn history_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CardQuery>,
) -> Result<Json<HistoryResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut entries = barkcli_core::storage::history::read_history(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    entries.reverse(); // newest first
    if let Some(card) = &query.card {
        entries.retain(|e| &e.card == card);
    }
    let entries = filter_entries(entries, &query.since, query.limit, |e| &e.at);
    Ok(Json(HistoryResponse { entries }))
}

pub(crate) async fn agenda_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<barkcli_core::commands::agenda::AgendaSummary>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let summary = barkcli_core::commands::agenda::get_agenda_summary(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(summary))
}

#[derive(serde::Serialize)]
pub(crate) struct ReportsResponse {
    board_name: String,
    total_cards: usize,
    completed_cards: usize,
    in_progress_cards: usize,
    blocked_cards: usize,
    todo_cards: usize,
    completion_rate: f32,
    total_effort: u32,
    completed_effort: u32,
    by_priority: std::collections::HashMap<String, usize>,
    by_column: std::collections::HashMap<String, usize>,
}

pub(crate) async fn reports_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<ReportsResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board = read_board(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let total_cards = board.cards.len();
    let completed_cards = board.cards.iter().filter(|c| c.column == "done").count();
    let in_progress_cards = board.cards.iter().filter(|c| c.column == "doing" || c.column == "review").count();
    let blocked_cards = board.cards.iter().filter(|c| c.blocked_by.is_some() || c.links.iter().any(|l| l.ty == barkcli_core::models::card::LinkType::BlockedBy)).count();
    let todo_cards = board.cards.iter().filter(|c| c.column == "todo").count();
    let completion_rate = board.completion_rate();
    let total_effort = board.total_effort();
    let completed_effort = board.completed_effort();

    let mut by_priority = std::collections::HashMap::new();
    let mut by_column = std::collections::HashMap::new();
    for c in &board.cards {
        *by_priority.entry(c.priority.clone()).or_insert(0) += 1;
        *by_column.entry(c.column.clone()).or_insert(0) += 1;
    }

    Ok(Json(ReportsResponse {
        board_name,
        total_cards,
        completed_cards,
        in_progress_cards,
        blocked_cards,
        todo_cards,
        completion_rate,
        total_effort,
        completed_effort,
        by_priority,
        by_column,
    }))
}

// ── Undo/Diff/Blame Handlers ──

pub(crate) async fn undo_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let undo_dir = board_dir.join("undo");
    let path = undo_dir.join(format!("{}.jsonl", board_name));

    if !path.exists() {
        return Ok(Json(serde_json::json!({ "ok": false, "message": "nothing to undo" })));
    }

    let content = std::fs::read_to_string(&path).map_err(|e| ServerError::internal(e.to_string()))?;
    let entries: Vec<barkcli_core::commands::undo::UndoEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();

    if entries.is_empty() {
        return Ok(Json(serde_json::json!({ "ok": false, "message": "nothing to undo" })));
    }

    let idx = entries.len() - 1;
    let board: Board = serde_yaml::from_str(&entries[idx].yaml)
        .map_err(|e| ServerError::internal(format!("invalid undo YAML: {}", e)))?;

    board_file::write_board(&board_name, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    // Remove the last entry
    let new_entries: Vec<&barkcli_core::commands::undo::UndoEntry> = entries[..idx].iter().collect();
    let new_content: String = new_entries
        .iter()
        .map(|e| format!("{}\n", serde_json::to_string(e).unwrap_or_default()))
        .collect();
    std::fs::write(&path, new_content).map_err(|e| ServerError::internal(e.to_string()))?;

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "undid": entries[idx].op,
        "card_id": entries[idx].card_id,
    })))
}

#[derive(Deserialize)]
pub(crate) struct SnapshotRequest {
    name: Option<String>,
    label: String,
}

pub(crate) async fn snapshot_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SnapshotRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snap_dir = board_dir.join("snapshots");
    std::fs::create_dir_all(&snap_dir).map_err(|e| ServerError::internal(e.to_string()))?;

    let board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    let yaml = serde_yaml::to_string(&board).map_err(|e| ServerError::internal(e.to_string()))?;

    let clean = req.label.replace(['/', '\\', ':'], "-");
    let path = snap_dir.join(format!("{}.yaml", clean));
    std::fs::write(&path, &yaml).map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "label": req.label })))
}

// ── Import/Export Handlers ──

#[derive(Deserialize)]
pub(crate) struct ExportQuery {
    name: Option<String>,
    format: Option<String>,
}

pub(crate) async fn export_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, ServerError> {
    let format_ext = match query.format.as_deref() {
        None | Some("yaml") => "yaml",
        Some("json") => "json",
        Some(_) => {
            return Err(ServerError::bad(
                "unsupported export format: expected 'yaml' or 'json'",
            ));
        }
    };

    let board_name = sanitize_name(&resolve_board_name(&state, query.name)?)?;
    let board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let (content, ct) = match format_ext {
        "json" => {
            let json = serde_json::to_string_pretty(&board)
                .map_err(|e| ServerError::internal(e.to_string()))?;
            (json, header::HeaderValue::from_static("application/json"))
        }
        _ => {
            let yaml = serde_yaml::to_string(&board)
                .map_err(|e| ServerError::internal(e.to_string()))?;
            (yaml, header::HeaderValue::from_static("text/yaml"))
        }
    };

    let filename = format!("{}.{}", board_name, format_ext);
    let cd = header::HeaderValue::from_str(&format!("attachment; filename=\"{}\"", filename))
        .map_err(|e| ServerError::internal(format!("invalid Content-Disposition header: {}", e)))?;
    Ok((
        StatusCode::OK,
        [(header::CONTENT_TYPE, ct), (header::CONTENT_DISPOSITION, cd)],
        content,
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct ImportRequest {
    yaml: Option<String>,
    json: Option<String>,
    name: Option<String>,
}

pub(crate) async fn import_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let is_json = req.json.is_some();
    let content = req.yaml.or(req.json)
        .ok_or_else(|| ServerError::bad("either 'yaml' or 'json' field required"))?;

    let board: Board = if is_json {
        serde_json::from_str(&content)
            .map_err(|e| ServerError::bad(format!("invalid JSON: {}", e)))?
    } else {
        serde_yaml::from_str(&content)
            .map_err(|e| ServerError::bad(format!("invalid YAML: {}", e)))?
    };

    if board.columns.is_empty() {
        return Err(ServerError::bad("board must have at least one column"));
    }

    let board_name = resolve_board_name(&state, req.name)?;
    board_file::write_board(&board_name, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "name": board_name, "cards": board.cards.len() })))
}

// ── Board CRUD Handlers ──

#[derive(Deserialize)]
pub(crate) struct CreateBoardRequest {
    title: String,
    description: Option<String>,
    columns: Option<Vec<String>>,
}

pub(crate) async fn create_board_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateBoardRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let name = barkcli_core::util::slug::to_slug(&req.title);
    if name.is_empty() {
        return Err(ServerError::bad("board name cannot be empty"));
    }

    let columns: Vec<String> = req.columns.unwrap_or_else(|| {
        vec!["todo".into(), "doing".into(), "review".into(), "done".into()]
    });

    let board = Board {
        title: req.title,
        description: req.description,
        columns: columns
            .iter()
            .map(|c| barkcli_core::models::Column::new(c, c))
            .collect(),
        cards: vec![],
    };

    board_file::write_board(&name, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "name": name })))
}

pub(crate) async fn delete_board_handler(
    State(state): State<Arc<AppState>>,
    Path(name): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let name = sanitize_name(&name)?;
    let path = board_file::board_path(&name)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    if path.exists() {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(ServerError::internal(err.to_string())),
        }
    }
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    // Idempotent: a board that is already gone is not a server error.
    Ok(Json(serde_json::json!({ "deleted": true, "name": name })))
}

// ── Card Comment Handler ──

#[derive(Deserialize)]
pub(crate) struct AddCommentRequest {
    author: String,
    text: String,
}

pub(crate) async fn add_comment_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<AddCommentRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let card = board.cards.iter_mut().find(|c| c.id == card_id)
        .ok_or_else(|| ServerError::bad(format!("card '{}' not found", card_id)))?;

    let comment = Comment {
        author: req.author,
        text: req.text,
        at: Utc::now(),
    };
    card.comments.push(comment);
    card.updated_at = chrono::Utc::now();

    board_file::write_board(&board_name, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
pub(crate) struct IntakeRequest {
    text: String,
    kind: Option<String>,
    board: Option<String>,
    backend: Option<String>,
    auto_run: Option<bool>,
}

pub(crate) async fn intake_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<IntakeRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if req.text.trim().is_empty() {
        return Err(ServerError::bad("text required"));
    }
    let board_name = resolve_board_name(&state, req.board)?;
    let mut args = vec![req.text.clone()];
    match req.kind.as_deref() {
        Some("bug") => args.push("--bug".into()),
        Some("feature") => args.push("--feature".into()),
        _ => {}
    }
    args.push("--board".into());
    args.push(board_name.clone());
    barkcli_core::commands::intake::run_intake(&args)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let out: serde_json::Value = std::fs::read_to_string(std::env::temp_dir().join("barkcli-intake-last.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::json!({}));

    let card_id = out.get("card_id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mut plan_val = serde_json::Value::Null;

    if !card_id.is_empty() {
        let b_name = req.backend.as_deref().unwrap_or("").to_lowercase();
        let k_name = req.kind.as_deref().unwrap_or("task").to_lowercase();

        let _ = barkcli_core::storage::board_file::update_board(&board_name, |b| {
            if let Some(c) = b.cards.iter_mut().find(|c| c.id == card_id) {
                if !b_name.is_empty() {
                    c.labels.retain(|l| !l.starts_with("agent:"));
                    c.labels.push(format!("agent:{}", b_name));
                    c.assignee = Some(b_name.clone());
                }
                c.labels.retain(|l| !l.starts_with("type:"));
                c.labels.push(format!("type:{}", k_name));
                c.touch();
            }
            Ok(())
        });

        if req.auto_run == Some(true) || (!b_name.is_empty() && b_name != "auto") {
            let target_backend = if b_name.is_empty() || b_name == "auto" { "board" } else { &b_name };
            if let Ok(p) = dispatch_backend_plan(&board_name, &card_id, target_backend, &req.text) {
                plan_val = p;
            }
        }
    }

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "board": board_name,
        "intake": out,
        "plan": plan_val
    })))
}

#[derive(Deserialize)]
pub(crate) struct CardPlanAndRunRequest {
    board: Option<String>,
    backend: Option<String>,
}

pub(crate) async fn card_plan_and_run_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Json(req): Json<CardPlanAndRunRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let b_name = req.backend.unwrap_or_else(|| "board".to_string()).to_lowercase();

    let plan_res = dispatch_backend_plan(&board_name, &card_id, &b_name, "")
        .map_err(|e| ServerError::internal(e))?;
    let _ = state.tx.send("reload".to_string());

    Ok(Json(serde_json::json!({
        "ok": true,
        "card_id": card_id,
        "board": board_name,
        "backend": b_name,
        "plan": plan_res,
        "status": "running"
    })))
}

// ── Documentation handlers ───────────────────────────────────────────────────

/// List available documentation files (public docs only, no internal/).
///
/// Docs live in `docs/content/*.md` in this repo; fall back to `docs/` for
/// legacy flat layouts.
pub(crate) async fn list_docs_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let docs_dir = docs_content_dir();
    let mut docs = Vec::new();

    if docs_dir.is_dir() {
        let entries = std::fs::read_dir(&docs_dir)
            .map_err(|e| ServerError::internal(format!("failed to read docs dir: {}", e)))?;

        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("md") {
                if let Some(name) = path.file_stem().and_then(|n| n.to_str()) {
                    // Only serve public .md files, exclude internal/ and other dirs
                    if !name.starts_with('.') {
                        // Read first line for title, or use filename
                        let title = std::fs::read_to_string(&path)
                            .ok()
                            .and_then(|content| {
                                content.lines().next().map(|line| {
                                    let t = line.trim_start_matches('#').trim();
                                    if t.is_empty() { name.to_string() } else { t.to_string() }
                                })
                            })
                            .unwrap_or_else(|| name.to_string());

                        docs.push(serde_json::json!({
                            "slug": name,
                            "title": title,
                        }));
                    }
                }
            }
        }
    }

    // Sort alphabetically
    docs.sort_by(|a, b| {
        a["slug"].as_str().unwrap_or("").cmp(b["slug"].as_str().unwrap_or(""))
    });

    Ok(Json(serde_json::json!({ "docs": docs })))
}

/// The directory documentation is served from: `docs/content/` when present
/// (current layout, shared with the fumadocs site), else `docs/` directly.
pub(crate) fn docs_content_dir() -> std::path::PathBuf {
    let content = std::path::Path::new("docs").join("content");
    if content.is_dir() {
        content
    } else {
        std::path::PathBuf::from("docs")
    }
}

/// Get a single documentation file by slug (e.g. /api/docs/COMMANDS).
pub(crate) async fn get_doc_handler(
    Path(file): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    // Sanitize: only allow alphanumeric, hyphens, underscores
    if file.is_empty() || file.len() > 100 || file.contains("..") || file.contains('/') || file.contains('\\') {
        return Err(ServerError::bad("invalid doc filename"));
    }

    let path = docs_content_dir().join(format!("{}.md", file));

    if !path.exists() {
        return Err(ServerError::bad(format!("doc '{}' not found", file)));
    }

    let content = std::fs::read_to_string(&path)
        .map_err(|e| ServerError::internal(format!("failed to read doc: {}", e)))?;

    Ok(Json(serde_json::json!({
        "slug": file,
        "content": content,
    })))
}

#[derive(Deserialize)]
pub(crate) struct AddScheduleRequest {
    intent: String,
    #[serde(default)]
    every: Option<String>,
    /// 5-field cron expression; alternative to `every`.
    #[serde(default)]
    cron: Option<String>,
    #[serde(default)]
    backend: Option<String>,
    #[serde(default)]
    board: Option<String>,
}

pub(crate) async fn list_schedules_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let entries = barkcli_core::commands::schedule::read_schedules()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(entries).unwrap_or(serde_json::json!([]))))
}

pub(crate) async fn add_schedule_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddScheduleRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board.clone())?;
    let backend = req.backend.unwrap_or_else(|| "opencode".into());
    use barkcli_core::commands::schedule::{self as schedule, When};
    let when = match (req.every.as_deref(), req.cron.clone()) {
        (Some(_), Some(_)) => return Err(ServerError::bad("use either every or cron, not both")),
        (_, Some(cron)) => {
            schedule::CronExpr::parse(&cron).map_err(|e| ServerError::bad(e.to_string()))?;
            When::Cron(cron)
        }
        (every, None) => When::Every(
            schedule::parse_every(every.unwrap_or("1h")).map_err(|e| ServerError::bad(e.to_string()))?,
        ),
    };
    let entry = schedule::add_schedule(&board_name, &req.intent, &when, &backend)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::to_value(entry).unwrap_or(serde_json::json!(null))))
}

pub(crate) async fn delete_schedule_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::commands::schedule::remove_schedule(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true})))
}

pub(crate) async fn run_schedules_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let ran = barkcli_core::commands::schedule::run_due_once()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({"ok": true, "ran": ran})))
}

#[derive(Deserialize)]
pub(crate) struct AddRuleRequest {
    title: String,
    body: String,
}

pub(crate) async fn list_rules_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let rules = barkcli_core::commands::rules::read_rules()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "rules": rules
            .into_iter()
            .map(|rule| serde_json::json!({"title": rule.title, "body": rule.body}))
            .collect::<Vec<_>>()
    })))
}

pub(crate) async fn add_rule_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AddRuleRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::commands::rules::add_rule(&req.title, &req.body)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true})))
}

pub(crate) async fn delete_rule_handler(
    State(state): State<Arc<AppState>>,
    Path(title): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::commands::rules::remove_rule(&title)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true})))
}
