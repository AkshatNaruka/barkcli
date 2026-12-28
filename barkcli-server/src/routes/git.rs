//! `git` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(serde::Serialize)]
pub(crate) struct DiffResponse {
    added: Vec<DiffCard>,
    removed: Vec<DiffCard>,
    moved: Vec<DiffMoved>,
}

#[derive(serde::Serialize)]
pub(crate) struct DiffCard {
    id: String,
    title: String,
    column: String,
}

#[derive(serde::Serialize)]
pub(crate) struct DiffMoved {
    id: String,
    title: String,
    from: String,
    to: String,
}

pub(crate) async fn diff_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<DiffResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let undo_dir = board_dir.join("undo");
    let path = undo_dir.join(format!("{}.jsonl", board_name));

    let current = read_board(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    if !path.exists() {
        return Ok(Json(DiffResponse { added: vec![], removed: vec![], moved: vec![] }));
    }

    let content = std::fs::read_to_string(&path).map_err(|e| ServerError::internal(e.to_string()))?;
    let entries: Vec<barkcli_core::commands::undo::UndoEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();

    if let Some(last) = entries.last() {
        let prev: Board = serde_yaml::from_str(&last.yaml)
            .map_err(|e| ServerError::internal(format!("invalid undo YAML: {}", e)))?;

        let added: Vec<DiffCard> = current.cards.iter()
            .filter(|c| !prev.cards.iter().any(|p| p.id == c.id))
            .map(|c| DiffCard { id: c.id.clone(), title: c.title.clone(), column: c.column.clone() })
            .collect();

        let removed: Vec<DiffCard> = prev.cards.iter()
            .filter(|p| !current.cards.iter().any(|c| c.id == p.id))
            .map(|c| DiffCard { id: c.id.clone(), title: c.title.clone(), column: c.column.clone() })
            .collect();

        let moved: Vec<DiffMoved> = current.cards.iter()
            .filter(|c| prev.cards.iter().any(|p| p.id == c.id && p.column != c.column))
            .filter_map(|c| {
                prev.cards.iter().find(|p| p.id == c.id).map(|p| DiffMoved {
                    id: c.id.clone(),
                    title: c.title.clone(),
                    from: p.column.clone(),
                    to: c.column.clone(),
                })
            })
            .collect();

        Ok(Json(DiffResponse { added, removed, moved }))
    } else {
        Ok(Json(DiffResponse { added: vec![], removed: vec![], moved: vec![] }))
    }
}

#[derive(serde::Serialize)]
pub(crate) struct BlameEntry {
    at: String,
    op: String,
}

#[derive(serde::Serialize)]
pub(crate) struct BlameResponse {
    card_id: String,
    entries: Vec<BlameEntry>,
}

pub(crate) async fn blame_handler(
    State(state): State<Arc<AppState>>,
    Path(card_id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<BlameResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let board_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let undo_dir = board_dir.join("undo");
    let path = undo_dir.join(format!("{}.jsonl", board_name));

    if !path.exists() {
        return Ok(Json(BlameResponse { card_id, entries: vec![] }));
    }

    let content = std::fs::read_to_string(&path).map_err(|e| ServerError::internal(e.to_string()))?;
    let entries: Vec<BlameEntry> = content
        .lines()
        .filter_map(|l| serde_json::from_str::<barkcli_core::commands::undo::UndoEntry>(l).ok())
        .filter(|e| e.card_id.as_deref() == Some(card_id.as_str()))
        .map(|e| BlameEntry { at: e.at, op: e.op })
        .collect();

    Ok(Json(BlameResponse { card_id, entries }))
}

// ── Git history & visualizer handlers ───────────────────────────────────────

#[derive(Deserialize)]
pub(crate) struct GitCommitsQuery {
    branch: Option<String>,
    since: Option<String>,
    limit: Option<usize>,
}

#[derive(Serialize)]
pub(crate) struct GitCommitsResponse {
    branch: String,
    branches: Vec<String>,
    commits: Vec<barkcli_core::history::git::RawCommit>,
}

pub(crate) async fn git_commits_handler(
    State(_state): State<Arc<AppState>>,
    Query(query): Query<GitCommitsQuery>,
) -> Result<Json<GitCommitsResponse>, ServerError> {
    if let Some(ref branch) = query.branch {
        barkcli_core::util::git::validate_git_ref(branch)
            .map_err(|e| ServerError::bad(e.to_string()))?;
    }
    if let Some(since) = query.since.as_deref() {
        barkcli_core::util::git::validate_git_sha(since)
            .map_err(|e| ServerError::bad(e.to_string()))?;
    }
    let limit = query.limit.unwrap_or(60).clamp(1, 300);
    let requested_branch = query.branch;
    let since = query.since;

    let response = tokio::task::spawn_blocking(move || -> Result<GitCommitsResponse, ServerError> {
        let root = barkcli_core::storage::board_dir::find_project_root()
            .unwrap_or_else(|_| std::path::PathBuf::from("."));
        let branches = barkcli_core::history::git::list_branches(&root);
        let current = barkcli_core::history::git::current_branch(&root);
        let branch = requested_branch.unwrap_or_else(|| {
            if current.is_empty() {
                "HEAD".to_string()
            } else {
                current
            }
        });
        barkcli_core::util::git::validate_git_ref(&branch)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        let commits = barkcli_core::history::git::read_commits(
            &root,
            &branch,
            since.as_deref(),
            limit,
        )
        .unwrap_or_default();

        Ok(GitCommitsResponse {
            branch,
            branches,
            commits,
        })
    })
    .await
    .map_err(|e| ServerError::internal(format!("git commits task failed: {e}")))??;

    Ok(Json(response))
}

#[derive(Serialize)]
pub(crate) struct GitDiffResponse {
    sha: String,
    message: String,
    diff: String,
    files_changed: Vec<String>,
    additions: u64,
    deletions: u64,
}

pub(crate) async fn git_diff_handler(
    State(_state): State<Arc<AppState>>,
    Path(sha): Path<String>,
) -> Result<Json<GitDiffResponse>, ServerError> {
    barkcli_core::util::git::validate_git_sha(&sha)
        .map_err(|e| ServerError::bad(e.to_string()))?;

    let response = tokio::task::spawn_blocking(move || -> Result<GitDiffResponse, ServerError> {
        let root = barkcli_core::storage::board_dir::find_project_root()
            .unwrap_or_else(|_| std::path::PathBuf::from("."));
        if !barkcli_core::history::git::commit_exists(&root, &sha) {
            return Err(ServerError::bad(format!("commit '{}' not found", sha)));
        }
        let message = barkcli_core::history::git::commit_message(&root, &sha)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        let diff = barkcli_core::history::git::commit_diff(&root, &sha)
            .map_err(|e| ServerError::bad(e.to_string()))?;
        let (files_changed, additions, deletions) =
            barkcli_core::history::git::commit_stats(&root, &sha).unwrap_or_default();

        Ok(GitDiffResponse {
            sha,
            message,
            diff,
            files_changed,
            additions,
            deletions,
        })
    })
    .await
    .map_err(|e| ServerError::internal(format!("git diff task failed: {e}")))??;

    Ok(Json(response))
}

#[derive(Deserialize)]
pub(crate) struct GitAssignRequest {
    board_name: Option<String>,
    commit_sha: Option<String>,
    title: String,
    description: Option<String>,
    column: Option<String>,
    priority: Option<String>,
    agent_id: Option<String>,
    files_context: Option<Vec<String>>,
    acceptance_criteria: Option<Vec<String>>,
}

#[derive(Serialize)]
pub(crate) struct GitAssignResponse {
    card_id: String,
    task_id: Option<String>,
    board_name: String,
    agent_id: Option<String>,
    title: String,
    status: String,
}

pub(crate) async fn git_assign_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<GitAssignRequest>,
) -> Result<Json<GitAssignResponse>, ServerError> {
    let board_name = resolve_board_name(&state, req.board_name)?;
    let title = req.title.trim().to_string();
    if title.is_empty() {
        return Err(ServerError::bad("Task title is required"));
    }

    let mut created_card_id = String::new();
    let target_col = req.column.clone();
    let card_desc = req.description.clone();
    let card_prio = req.priority.clone();
    let acc_criteria = req.acceptance_criteria.clone().unwrap_or_default();
    let files = req.files_context.clone().unwrap_or_default();
    let commit_sha_opt = req.commit_sha.clone();
    let assigned_agent_req = req.agent_id.clone().filter(|s| !s.trim().is_empty());

    // 1. Update board atomically with lock
    barkcli_core::storage::board_file::update_board(&board_name, |board| {
        let existing_ids: Vec<String> = board.cards.iter().map(|c| c.id.clone()).collect();
        let fresh_id = barkcli_core::util::slug::unique_slug(&title, &existing_ids);
        created_card_id = fresh_id.clone();

        let col_id = target_col.clone().unwrap_or_else(|| {
            board.columns.first().map(|c| c.id.clone()).unwrap_or_else(|| "todo".into())
        });

        let mut card = barkcli_core::models::card::Card::new(&fresh_id, &title, &col_id);
        card.priority = card_prio.clone().unwrap_or_else(|| "medium".into());
        card.description = card_desc.clone();
        card.acceptance_criteria = acc_criteria.clone();
        if let Some(ref aid) = assigned_agent_req {
            card.assignee = Some(aid.clone());
        }

        let mut labels = vec!["git".to_string()];
        if let Some(ref sha) = commit_sha_opt {
            labels.push(format!("commit:{}", &sha[..7.min(sha.len())]));
        }
        card.labels = labels;

        board.cards.push(card);
        Ok(())
    }).map_err(|e| ServerError::internal(format!("Failed to save board card: {}", e)))?;

    // 2. Create task in task queue
    let tasks_dir = barkcli_core::storage::board_dir::find_board_dir()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .join("tasks");
    let _ = std::fs::create_dir_all(&tasks_dir);
    let tasks_path = tasks_dir.join(format!("{}.json", board_name));

    let mut queue = if tasks_path.exists() {
        TaskQueue::load(&tasks_path).unwrap_or_else(|_| TaskQueue::new())
    } else {
        TaskQueue::new()
    };

    let context_files: Vec<barkcli_core::agent::queue::FileContext> = files
        .into_iter()
        .map(|path| barkcli_core::agent::queue::FileContext {
            content: std::fs::read_to_string(&path).ok(),
            symbols: Vec::new(),
            call_graph: None,
            test_coverage: None,
            path,
        })
        .collect();

    let task = barkcli_core::agent::queue::create_task(
        &created_card_id,
        &title,
        req.description.as_deref().unwrap_or(""),
        req.acceptance_criteria.clone().unwrap_or_default(),
        context_files,
        req.priority.as_deref().unwrap_or("medium"),
    );

    let mut assigned_agent = None;
    let mut status = "created".to_string();

    if let Some(ref agent_id) = assigned_agent_req {
        if queue.claim(&task.id, agent_id, None, 60).is_ok() {
            let _ = agent_start_task(agent_id, &task.id);
            assigned_agent = Some(agent_id.clone());
            status = "assigned".to_string();
        }
    }

    queue.add(task.clone());
    let _ = queue.save(&tasks_path);

    // 3. Broadcast reload
    let _ = state.tx.send("reload".to_string());

    Ok(Json(GitAssignResponse {
        card_id: created_card_id,
        task_id: Some(task.id),
        board_name,
        agent_id: assigned_agent,
        title,
        status,
    }))
}

pub(crate) async fn git_status_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let status = tokio::task::spawn_blocking(|| -> Result<barkcli_core::repo::GitStatus, ServerError> {
        let root = barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        barkcli_core::repo::git_status(&root).map_err(|e| ServerError::internal(e.to_string()))
    })
    .await
    .map_err(|e| ServerError::internal(format!("git status task failed: {e}")))??;
    Ok(Json(
        serde_json::to_value(status).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn git_working_diff_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let diff = tokio::task::spawn_blocking(|| -> Result<barkcli_core::repo::GitWorkingDiff, ServerError> {
        let root = barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        barkcli_core::repo::git_working_diff(&root)
            .map_err(|e| ServerError::internal(e.to_string()))
    })
    .await
    .map_err(|e| ServerError::internal(format!("git working diff task failed: {e}")))??;
    Ok(Json(
        serde_json::to_value(diff).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

pub(crate) async fn git_worktrees_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let worktrees = tokio::task::spawn_blocking(|| -> Result<Vec<barkcli_core::repo::WorktreeInfo>, ServerError> {
        let root = barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        barkcli_core::repo::git_worktrees(&root).map_err(|e| ServerError::internal(e.to_string()))
    })
    .await
    .map_err(|e| ServerError::internal(format!("git worktrees task failed: {e}")))??;
    Ok(Json(
        serde_json::to_value(worktrees).unwrap_or_else(|_| serde_json::json!([])),
    ))
}

#[derive(Deserialize)]
pub(crate) struct GitCommitRequest {
    message: String,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    card_id: Option<String>,
}

pub(crate) async fn git_commit_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<GitCommitRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let state_for_task = state.clone();
    let (root, commit) = tokio::task::spawn_blocking(
        move || -> Result<(std::path::PathBuf, barkcli_core::repo::GitCommitResult), ServerError> {
            let root = barkcli_core::repo::project_root()
                .map_err(|e| ServerError::internal(e.to_string()))?;
            let commit = barkcli_core::repo::git_commit(&root, &req.message, &req.paths)
                .map_err(|e| ServerError::bad(e.to_string()))?;
            if let Some(card_id) = req.card_id.filter(|id| !id.trim().is_empty()) {
                let board_name = resolve_board_name(&state_for_task, params.name)?;
                let _ = barkcli_core::storage::board_file::update_board(&board_name, |board| {
                    if let Some(card) = board.cards.iter_mut().find(|card| card.id == card_id) {
                        card.labels.push(format!("commit:{}", commit.sha));
                        card.updated_at = Utc::now();
                    }
                    Ok(())
                });
            }
            Ok((root, commit))
        },
    )
    .await
    .map_err(|e| ServerError::internal(format!("git commit task failed: {e}")))??;
    state.review_queue_cache.invalidate_project(&root);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "sha": commit.sha,
        "message": commit.message,
        "files": commit.files,
    })))
}

#[derive(Deserialize)]
pub(crate) struct GitPushRequest {
    #[serde(default)]
    remote: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    confirm: bool,
}

pub(crate) async fn git_push_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<GitPushRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if !req.dry_run && !req.confirm {
        return Err(ServerError::bad("push requires confirm=true"));
    }
    let dry_run = req.dry_run;
    let (remote, branch, output) = tokio::task::spawn_blocking(
        move || -> Result<(String, String, String), ServerError> {
            let root = barkcli_core::repo::project_root()
                .map_err(|e| ServerError::internal(e.to_string()))?;
            let status = barkcli_core::repo::git_status(&root)
                .map_err(|e| ServerError::internal(e.to_string()))?;
            let remote = req.remote.unwrap_or_else(|| "origin".into());
            let branch = req.branch.unwrap_or(status.branch);
            let output = barkcli_core::repo::git_push(&root, &remote, &branch, dry_run)
                .map_err(|e| ServerError::bad(e.to_string()))?;
            Ok((remote, branch, output))
        },
    )
    .await
    .map_err(|e| ServerError::internal(format!("git push task failed: {e}")))??;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "remote": remote,
        "branch": branch,
        "dry_run": dry_run,
        "output": output,
    })))
}

#[derive(Deserialize)]
pub(crate) struct GitMergeRequest {
    branch: String,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    confirm: bool,
}

pub(crate) async fn git_merge_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<GitMergeRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if !req.confirm {
        return Err(ServerError::bad("merge requires confirm=true"));
    }
    let (root, branch, output, head) = tokio::task::spawn_blocking(
        move || -> Result<(std::path::PathBuf, String, String, Option<String>), ServerError> {
            let root = barkcli_core::repo::project_root()
                .map_err(|e| ServerError::internal(e.to_string()))?;
            let status = barkcli_core::repo::git_status(&root)
                .map_err(|e| ServerError::internal(e.to_string()))?;
            if !status.clean {
                return Err(ServerError::bad(
                    "commit or stash working tree changes before merging",
                ));
            }
            let output = barkcli_core::repo::git_merge(&root, &req.branch, req.message.as_deref())
                .map_err(|e| ServerError::bad(e.to_string()))?;
            let head = barkcli_core::util::git::current_commit(&root);
            Ok((root, req.branch, output, head))
        },
    )
    .await
    .map_err(|e| ServerError::internal(format!("git merge task failed: {e}")))??;
    state.review_queue_cache.invalidate_project(&root);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "branch": branch,
        "output": output,
        "head": head,
    })))
}

#[derive(Deserialize)]
pub(crate) struct GitPrRequest {
    title: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    confirm: bool,
}

pub(crate) async fn git_pr_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<GitPrRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if !req.dry_run && !req.confirm {
        return Err(ServerError::bad("creating a pull request requires confirm=true"));
    }
    let dry_run = req.dry_run;
    let output = tokio::task::spawn_blocking(move || -> Result<String, ServerError> {
        let root = barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        barkcli_core::repo::git_pr(
            &root,
            &req.title,
            req.body.as_deref().unwrap_or(""),
            req.base.as_deref(),
            req.draft,
            dry_run,
        )
        .map_err(|e| ServerError::bad(e.to_string()))
    })
    .await
    .map_err(|e| ServerError::internal(format!("git pr task failed: {e}")))??;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "dry_run": dry_run,
        "output": output,
    })))
}

#[derive(Debug, Deserialize, Default)]
pub(crate) struct GitListPrsQuery {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub(crate) async fn git_list_prs_handler(
    Query(query): Query<GitListPrsQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let prs = tokio::task::spawn_blocking(
        move || -> Result<Vec<barkcli_core::repo::PullRequestInfo>, ServerError> {
            let root = barkcli_core::repo::project_root()
                .map_err(|e| ServerError::internal(e.to_string()))?;
            Ok(
                barkcli_core::repo::git_list_prs(&root, query.state.as_deref(), query.limit)
                    .unwrap_or_default(),
            )
        },
    )
    .await
    .map_err(|e| ServerError::internal(format!("git list prs task failed: {e}")))??;
    Ok(Json(serde_json::json!({
        "pull_requests": prs,
    })))
}

pub(crate) async fn git_get_pr_handler(
    Path(number): Path<u64>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let detail = tokio::task::spawn_blocking(
        move || -> Result<barkcli_core::repo::PullRequestDetail, ServerError> {
            let root = barkcli_core::repo::project_root()
                .map_err(|e| ServerError::internal(e.to_string()))?;
            barkcli_core::repo::git_pr_detail(&root, number)
                .map_err(|e| ServerError::bad(e.to_string()))
        },
    )
    .await
    .map_err(|e| ServerError::internal(format!("git get pr task failed: {e}")))??;
    Ok(Json(serde_json::json!({
        "pull_request": detail,
    })))
}
