//! `checkpoints` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Checkpoint Handlers ──

#[derive(Deserialize)]
pub(crate) struct CheckpointQuery {
    name: Option<String>,
}

#[derive(serde::Serialize)]
pub(crate) struct CheckpointEntry {
    kind: String,
    id: String,
    saved_at: String,
}

#[derive(serde::Serialize)]
pub(crate) struct CheckpointsListResponse {
    checkpoints: Vec<CheckpointEntry>,
}

pub(crate) async fn list_checkpoints_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CheckpointQuery>,
) -> Result<Json<CheckpointsListResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snap_dir = board_dir.join("snapshots");

    let mut checkpoints = Vec::new();

    if snap_dir.is_dir() {
        // Manual checkpoints
        if let Ok(entries) = std::fs::read_dir(&snap_dir) {
            for entry in entries.filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.extension().and_then(|s| s.to_str()) == Some("yaml") {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        let saved_at = std::fs::metadata(&path)
                            .and_then(|m| m.modified())
                            .ok()
                            .map(|t| {
                                let dt: chrono::DateTime<chrono::Utc> = t.into();
                                dt.format("%Y-%m-%d %H:%M").to_string()
                            })
                            .unwrap_or_else(|| "-".into());
                        checkpoints.push(CheckpointEntry {
                            kind: "manual".into(),
                            id: stem.to_string(),
                            saved_at,
                        });
                    }
                }
            }
        }

        // Auto checkpoints
        let auto_dir = snap_dir.join("auto");
        if auto_dir.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&auto_dir) {
                for entry in entries.filter_map(|e| e.ok()) {
                    let path = entry.path();
                    if path.extension().and_then(|s| s.to_str()) == Some("yaml") {
                        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                            let saved_at = std::fs::metadata(&path)
                                .and_then(|m| m.modified())
                                .ok()
                                .map(|t| {
                                    let dt: chrono::DateTime<chrono::Utc> = t.into();
                                    dt.format("%Y-%m-%d %H:%M").to_string()
                                })
                                .unwrap_or_else(|| "-".into());
                            checkpoints.push(CheckpointEntry {
                                kind: "auto".into(),
                                id: stem.to_string(),
                                saved_at,
                            });
                        }
                    }
                }
            }
        }
    }

    checkpoints.sort_by(|a, b| a.saved_at.cmp(&b.saved_at));
    Ok(Json(CheckpointsListResponse { checkpoints }))
}

#[derive(Deserialize)]
pub(crate) struct SaveCheckpointRequest {
    label: Option<String>,
}

pub(crate) async fn save_checkpoint_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CheckpointQuery>,
    Json(req): Json<SaveCheckpointRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let label = req.label.unwrap_or_else(|| {
        chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
    });

    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snap_dir = board_dir.join("snapshots");
    std::fs::create_dir_all(&snap_dir).map_err(|e| ServerError::internal(e.to_string()))?;

    let board = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    let yaml = serde_yaml::to_string(&board).map_err(|e| ServerError::internal(e.to_string()))?;

    let clean = label.replace(['/', '\\', ':'], "-");
    let path = snap_dir.join(format!("{}.yaml", clean));
    std::fs::write(&path, &yaml).map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "label": label })))
}

pub(crate) async fn restore_checkpoint_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<CheckpointQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let snap_dir = board_dir.join("snapshots");
    let clean = id.replace(['/', '\\', ':'], "-");

    // Search in manual and auto dirs
    let mut yaml_content = None;
    for candidate in [
        snap_dir.join(format!("{}.yaml", clean)),
        snap_dir.join("auto").join(format!("{}.yaml", clean)),
    ] {
        if candidate.exists() {
            yaml_content = Some(std::fs::read_to_string(&candidate)
                .map_err(|e| ServerError::internal(e.to_string()))?);
            break;
        }
    }

    let yaml = yaml_content.ok_or_else(|| ServerError::bad(format!("checkpoint '{}' not found", id)))?;
    let board: Board = serde_yaml::from_str(&yaml)
        .map_err(|e| ServerError::internal(format!("invalid checkpoint YAML: {}", e)))?;

    // Save undo state before restoring
    let _ = barkcli_core::commands::undo::save_undo_state(&board_name, "checkpoint-restore", None);

    board_file::write_board(&board_name, &board)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    state.invalidate_review_queue_current_project();
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "ok": true, "restored": id })))
}
