//! `review` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Deserialize)]
pub(crate) struct ReviewRequest {
    board: Option<String>,
    all: Option<bool>,
    auto: Option<bool>,
}

pub(crate) async fn review_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ReviewRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.board)?;
    let mut args = Vec::new();
    if req.all.unwrap_or(true) {
        args.push("--all".to_string());
    }
    if req.auto.unwrap_or(true) {
        args.push("--auto".to_string());
    }
    args.push("--board".to_string());
    args.push(board_name.clone());
    barkcli_core::commands::review::run_review(&args)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "board": board_name, "reviewed": true })))
}

// ---------------------------------------------------------------------------
// Review, repository, editor, and ship (M4)
// ---------------------------------------------------------------------------

pub(crate) async fn review_state_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let state = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .load(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(state).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct ReviewViewedRequest {
    path: String,
    viewed: bool,
}

pub(crate) async fn review_viewed_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ReviewViewedRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let mut review = store
        .load(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    review.mark_viewed(&req.path, req.viewed);
    store
        .save(&review)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(review).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct ReviewCommentRequest {
    path: String,
    #[serde(default)]
    line: Option<u32>,
    #[serde(default)]
    side: Option<String>,
    body: String,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    author: Option<String>,
}

pub(crate) async fn review_add_comment_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(req): Json<ReviewCommentRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let mut review = store
        .load(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let comment = review
        .add_comment(
            &req.path,
            req.line,
            req.side,
            &req.body,
            req.author.as_deref().unwrap_or("you"),
            req.run_id,
        )
        .map_err(|e| ServerError::bad(e.to_string()))?;
    store
        .save(&review)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(comment).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct ResolveCommentRequest {
    resolved: bool,
}

pub(crate) async fn review_resolve_comment_handler(
    State(state): State<Arc<AppState>>,
    Path((id, comment_id)): Path<(String, String)>,
    Json(req): Json<ResolveCommentRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let mut review = store
        .load(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    let comment = review
        .resolve_comment(&comment_id, req.resolved)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    store
        .save(&review)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(
        serde_json::to_value(comment).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn review_delete_comment_handler(
    State(state): State<Arc<AppState>>,
    Path((id, comment_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let store = barkcli_core::review::ReviewStore::from_project()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let mut review = store
        .load(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    review
        .delete_comment(&comment_id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    store
        .save(&review)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "deleted": comment_id })))
}

#[derive(Deserialize)]
pub(crate) struct ReviewQueueQuery {
    #[serde(default)]
    board: Option<String>,
    #[serde(default)]
    all: Option<bool>,
    #[serde(default)]
    limit: Option<usize>,
    /// Aggregate the queue across every recent project. Items carry
    /// `project_root` / `project_name` so the UI can switch project on open.
    #[serde(default)]
    all_projects: Option<bool>,
}

pub(crate) fn project_board_files(root: &std::path::Path) -> Vec<(String, Board)> {
    let mut boards = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return boards;
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("board"))
        .collect();
    paths.sort();
    for path in paths {
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if let Ok(content) = std::fs::read_to_string(&path) {
            if let Ok(board) = serde_yaml::from_str::<Board>(&content) {
                boards.push((name.to_string(), board));
            }
        }
    }
    boards
}

fn collect_project_roots() -> Vec<std::path::PathBuf> {
    let current = project_root_or_cwd()
        .canonicalize()
        .unwrap_or_else(|_| project_root_or_cwd());
    let mut roots = vec![current];
    for root in read_desktop_recent_project_roots() {
        let canonical = root.canonicalize().unwrap_or(root);
        if !roots.iter().any(|known| known == &canonical) {
            roots.push(canonical);
        }
    }
    roots
}

fn count_board_review_cards(board: &Board, include_doing: bool) -> (usize, usize) {
    let mut review = 0usize;
    let mut doing = 0usize;
    for card in &board.cards {
        if card.column == "review" {
            review += 1;
        } else if include_doing && card.column == "doing" {
            doing += 1;
        }
    }
    (review, doing)
}

pub(crate) async fn review_count_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReviewQueueQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let payload = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ServerError> {
        if query.all_projects.unwrap_or(false) {
            let mut review = 0usize;
            let mut doing = 0usize;
            for root in collect_project_roots() {
                for (_board_name, board) in project_board_files(&root) {
                    let (r, d) = count_board_review_cards(&board, true);
                    review += r;
                    doing += d;
                }
            }
            return Ok(serde_json::json!({
                "count": review + doing,
                "review": review,
                "doing": doing,
            }));
        }

        let board_name = resolve_board_name(&state, query.board)?;
        let board = barkcli_core::storage::board_file::read_board(&board_name)
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let include_doing = query.all.unwrap_or(false);
        let (review, doing) = count_board_review_cards(&board, include_doing);
        Ok(serde_json::json!({
            "count": review + doing,
            "review": review,
            "doing": doing,
        }))
    })
    .await
    .map_err(|e| ServerError::internal(format!("review count task failed: {e}")))??;

    Ok(Json(payload))
}

pub(crate) async fn review_queue_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ReviewQueueQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if query.all_projects.unwrap_or(false) {
        let project_snapshots = tokio::task::spawn_blocking(|| {
            let roots = collect_allowed_project_roots();
            roots
                .into_iter()
                .map(|root| {
                    let name = project_display_name(&root);
                    let (fingerprint, board_names) = compute_project_fingerprint(&root);
                    (root, name, fingerprint, board_names)
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| ServerError::internal(e.to_string()))?;

        let allowed_roots: Vec<std::path::PathBuf> = project_snapshots
            .iter()
            .map(|(root, _, _, _)| root.clone())
            .collect();
        state.review_queue_cache.retain_projects(&allowed_roots);

        let mut items: Vec<serde_json::Value> = Vec::new();
        for (root, name, fingerprint, board_names) in project_snapshots {
            for board_name in board_names {
                let Ok(queue) = state
                    .review_queue_cache
                    .get_or_build_board_queue(&root, &board_name, true, fingerprint)
                    .await
                else {
                    continue;
                };
                for item in queue.iter() {
                    let mut value = serde_json::to_value(item).unwrap_or_default();
                    if let Some(obj) = value.as_object_mut() {
                        obj.insert("project_root".into(), serde_json::json!(root.display().to_string()));
                        obj.insert("project_name".into(), serde_json::json!(name));
                        obj.insert("board".into(), serde_json::json!(board_name));
                    }
                    items.push(value);
                }
            }
        }
        if let Some(limit) = query.limit {
            items.truncate(limit);
        }
        return Ok(Json(serde_json::json!({ "items": items })));
    }

    let state_for_resolve = state.clone();
    let requested_board = query.board.clone();
    let (root, board_name, fingerprint) = tokio::task::spawn_blocking(move || {
        let board_name = resolve_board_name(&state_for_resolve, requested_board)?;
        let root = barkcli_core::storage::board_dir::find_project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let canonical = canonicalize_or_self(&root);
        let (fingerprint, _) = compute_project_fingerprint(&canonical);
        Ok::<_, ServerError>((canonical, board_name, fingerprint))
    })
    .await
    .map_err(|e| ServerError::internal(e.to_string()))??;

    let cached = state
        .review_queue_cache
        .get_or_build_board_queue(&root, &board_name, query.all.unwrap_or(false), fingerprint)
        .await
        .map_err(ServerError::internal)?;

    let items: Vec<_> = match query.limit {
        Some(limit) => cached.iter().take(limit).cloned().collect(),
        None => cached.as_ref().clone(),
    };
    Ok(Json(serde_json::json!({ "items": items })))
}
