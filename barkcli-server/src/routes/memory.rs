//! `memory` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

/// Query params for `POST /api/context/file/digest`.
#[derive(serde::Deserialize)]
pub(crate) struct ContextDigestQuery { name: Option<String>, polish: Option<bool> }

/// Query params for `POST /api/context/wire`.
#[derive(serde::Deserialize)]
pub(crate) struct ContextWireQuery { name: Option<String>, all: Option<bool> }

#[derive(serde::Serialize)]
pub(crate) struct ContextResponse {
    cards: std::collections::HashMap<String, barkcli_core::models::context::CardContext>,
    index: std::collections::HashMap<String, Vec<String>>,
}

pub(crate) async fn context_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<ContextResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let ctx = read_context(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(ContextResponse { cards: ctx.cards, index: ctx.index }))
}

#[derive(serde::Serialize)]
pub(crate) struct SyncResponse {
    ok: bool,
    touched: usize,
    message: String,
}

pub(crate) async fn sync_context_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<SyncResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let board = read_board(&board_name).map_err(|e| ServerError::internal(format!("read: {}", e)))?;
    if board.cards.is_empty() {
        return Ok(Json(SyncResponse { ok: true, touched: 0, message: "no cards".into() }));
    }
    let mut ctx = read_context(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let head = barkcli_core::util::git::current_commit(&root);
    let last_commit_files = barkcli_core::util::git::last_commit_files(&root);
    let dirty = barkcli_core::util::git::dirty_files(&root);

    let mut touched = 0usize;
    for (_card_id, entry) in ctx.cards.iter_mut() {
        if entry.files.is_empty() {
            continue;
        }
        let mut card_touched = false;
        for f in entry.files.iter_mut() {
            let in_last_commit = last_commit_files.iter().any(|p| paths_match(p, &f.path));
            let is_dirty = dirty.iter().any(|p| paths_match(p, &f.path));
            if in_last_commit {
                f.last_commit = head.clone();
                f.status = "clean".into();
                card_touched = true;
            } else if is_dirty {
                f.status = "changed".into();
                card_touched = true;
            } else if f.status == "unknown" || f.status == "changed" {
                f.status = "clean".into();
            }
        }
        if card_touched {
            touched += 1;
        }
    }
    ctx.rebuild_index();
    barkcli_core::storage::context::write_context(&board_name, &ctx)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(SyncResponse {
        ok: true,
        touched,
        message: format!("{} card(s) touched", touched),
    }))
}

pub(crate) async fn clear_context_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    barkcli_core::storage::context::remove_context(&board_name);
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({"ok": true})))
}

/// `GET /api/context/file` — the living project_context.md: raw content plus
/// parsed block metadata (staleness, src, manual flag, tokens) for the web
/// heat map. Auto-generates the file on first call.
pub(crate) async fn context_file_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let root = barkcli_core::context_file::project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let path = barkcli_core::context_file::file_path(&root);

    let mut generated = false;
    if !path.exists() {
        let opts = barkcli_core::context_file::DigestOpts {
            quiet: true,
            ..Default::default()
        };
        if barkcli_core::context_file::digest::run_digest_core(&board_name, &opts).is_ok() {
            generated = true;
        }
    }
    if !path.exists() {
        return Ok(Json(serde_json::json!({
            "exists": false,
            "board": board_name,
            "hint": "run `barkcli context prime` to bootstrap it"
        })));
    }

    let content = std::fs::read_to_string(&path)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let parsed = barkcli_core::context_file::parse(&content);
    let cf_state = barkcli_core::context_file::read_state(&board_name).unwrap_or_default();

    let blocks: Vec<serde_json::Value> = parsed
        .blocks
        .iter()
        .map(|b| {
            serde_json::json!({
                "id": b.meta.id,
                "heading": b.heading.trim_start_matches('#').trim(),
                "src": b.meta.src,
                "updated": b.meta.updated,
                "staleness": b.meta.staleness,
                "manual": b.meta.manual,
                "tokens": barkcli_core::context_file::estimate_tokens(&b.body.join("\n")),
                "body": b.body.join("\n"),
            })
        })
        .collect();

    Ok(Json(serde_json::json!({
        "exists": true,
        "generated": generated,
        "board": board_name,
        "file": path.display().to_string(),
        "content": content,
        "blocks": blocks,
        "total_tokens": barkcli_core::context_file::estimate_tokens(&content),
        "budget_tokens": cf_state.budget_tokens,
        "last_run": cf_state.last_run,
        "evicted_last_run": cf_state.evicted_last_run,
        "agent_files": barkcli_core::context_file::agents::inspect_agent_files(&root),
    })))
}

/// `POST /api/context/wire` — point every agent instruction file at the living
/// context file. Default creates the core + detected files; `?all=1` seeds
/// every surface barkcli knows. Idempotent: existing blocks are refreshed.
pub(crate) async fn context_wire_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ContextWireQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let root = barkcli_core::context_file::project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let mode = if query.all.unwrap_or(false) {
        barkcli_core::context_file::agents::WireMode::All
    } else {
        barkcli_core::context_file::agents::WireMode::Create
    };
    let files = barkcli_core::context_file::agents::sync_agent_files(&root, mode);
    let (claude, agents) = barkcli_core::context_file::agents::core_flags(&files);
    if let Ok(mut state_file) = barkcli_core::context_file::read_state(&board_name) {
        state_file.wired_claude = claude;
        state_file.wired_agents = agents;
        let _ = barkcli_core::context_file::write_state(&board_name, &state_file);
    }
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "root": root.display().to_string(),
        "files": files,
    })))
}

/// `POST /api/context/file/digest` — trigger a regeneration from the web app.
pub(crate) async fn context_file_digest_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<ContextDigestQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    // Opt-in LLM brief rewrite (?polish=1) — facts-only guard inside digest.
    let polish = query
        .polish
        .unwrap_or(false);
    let opts = barkcli_core::context_file::DigestOpts {
        quiet: true,
        polish,
        ..Default::default()
    };
    let report = barkcli_core::context_file::digest::run_digest_core(&board_name, &opts)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "regenerated": true,
        "board": board_name,
        "tokens": report.total_tokens,
        "added": report.added,
        "rewritten": report.rewritten,
        "evicted": report.evicted,
        "preserved_manual": report.preserved_manual,
        "flagged_stale": report
            .flagged_stale
            .iter()
            .map(|(id, s)| format!("{} ({:.2})", id, s))
            .collect::<Vec<_>>(),
    })))
}

pub(crate) fn paths_match(changed: &str, mapped: &str) -> bool {
    let changed = changed.trim_start_matches("./").trim_end_matches('/');
    let mapped = mapped.trim_start_matches("./");
    changed == mapped
        || changed.ends_with(&format!("/{}", mapped))
        || mapped.ends_with(&format!("/{}", changed))
        || mapped.starts_with(&format!("{}/", changed))
}

#[derive(serde::Serialize)]
pub(crate) struct CodeResponse {
    results: Vec<CodeHit>,
}

#[derive(serde::Serialize)]
pub(crate) struct CodeHit {
    path: String,
    symbols: Vec<String>,
    cards: Vec<String>,
}

#[derive(Deserialize)]
pub(crate) struct CodeQuery {
    name: Option<String>,
    q: Option<String>,
    top: Option<usize>,
}

pub(crate) async fn code_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<CodeQuery>,
) -> Result<Json<CodeResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?
        .to_string_lossy()
        .into_owned();
    let index = {
        let mut guard = state.code_cache.lock().await;
        let stale = guard
            .as_ref()
            .map(|c| c.root != root || c.built_at.elapsed().as_secs() > 5)
            .unwrap_or(true);
        if stale {
            let index = Arc::new(SymbolIndex::build(std::path::Path::new(&root)));
            *guard = Some(CodeCache { root: root.clone(), built_at: Instant::now(), index });
        }
        guard.as_ref().unwrap().index.clone()
    };

    let hits = index.search(&query.q.unwrap_or_default(), query.top.unwrap_or(10));
    let ctx = read_context(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    let board = read_board(&board_name).ok();

    let results = hits
        .into_iter()
        .map(|hit| {
            let cards = ctx
                .index
                .get(&hit.path)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|id| {
                    board
                        .as_ref()
                        .map(|b| b.cards.iter().any(|c| c.id == *id))
                        .unwrap_or(false)
                })
                .collect::<Vec<_>>();
            CodeHit { path: hit.path, symbols: hit.matched_symbols, cards }
        })
        .collect();
    Ok(Json(CodeResponse { results }))
}

// ── Memory Handlers ──

#[derive(Deserialize)]
pub(crate) struct MemoryQuery {
    name: Option<String>,
    q: Option<String>,
    tier: Option<String>,
    limit: Option<usize>,
}

#[derive(serde::Serialize)]
pub(crate) struct MemoryListResponse {
    memories: Vec<MemoryEntry>,
    total: usize,
}

pub(crate) async fn list_memory_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<MemoryQuery>,
) -> Result<Json<MemoryListResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let results = if let Some(ref q) = query.q {
        let top = query.limit.unwrap_or(50);
        store.search(q, top).into_iter().cloned().collect()
    } else if let Some(ref tier_str) = query.tier {
        let tier = match tier_str.as_str() {
            "working" => MemoryTier::Working,
            "short_term" | "short-term" => MemoryTier::ShortTerm,
            "long_term" | "long-term" => MemoryTier::LongTerm,
            "external" => MemoryTier::External,
            _ => return Err(ServerError::bad(format!("invalid tier: {}", tier_str))),
        };
        let limit = query.limit.unwrap_or(100);
        store.by_tier(tier).into_iter().take(limit).cloned().collect()
    } else {
        let limit = query.limit.unwrap_or(50);
        store.recent(limit).into_iter().cloned().collect()
    };

    let total = store.len();
    Ok(Json(MemoryListResponse { memories: results, total }))
}

#[derive(Deserialize)]
pub(crate) struct AddMemoryRequest {
    content: String,
    tier: Option<String>,
    tags: Option<Vec<String>>,
    source: Option<String>,
}

pub(crate) async fn add_memory_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<AddMemoryRequest>,
) -> Result<Json<MemoryEntry>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let tier = match req.tier.as_deref().unwrap_or("short_term") {
        "working" => MemoryTier::Working,
        "short_term" | "short-term" => MemoryTier::ShortTerm,
        "long_term" | "long-term" => MemoryTier::LongTerm,
        "external" => MemoryTier::External,
        _ => return Err(ServerError::bad("invalid tier")),
    };

    let mut entry = MemoryEntry::new(&req.content, tier);
    if let Some(tags) = req.tags {
        entry.tags = tags;
    }
    entry.source = req.source;

    store.add(entry.clone());
    store.save().map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(entry))
}

pub(crate) async fn delete_memory_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let before = store.len();
    store.memory.entries.retain(|e| e.id != id);
    let removed = store.len() < before;

    store.save().map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());

    Ok(Json(serde_json::json!({ "deleted": removed })))
}

pub(crate) async fn ingest_memory_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let report = barkcli_core::memory::ingest::ingest(&board_name, true)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "sessions_ingested": report.sessions_ingested,
        "memories_added": report.memories_added,
        "consolidated": report.consolidated,
    })))
}

pub(crate) async fn consolidate_memory_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;
    let report = store.consolidate();
    store.save().map_err(|e| ServerError::internal(e.to_string()))?;
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "promoted": report.promoted,
        "compressed": report.compressed,
        "evicted": report.evicted,
    })))
}

pub(crate) async fn brain_graph_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let graph = barkcli_core::brain::graph::BrainGraph::load(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "nodes": graph.nodes, "edges": graph.edges })))
}

pub(crate) async fn brain_node_handler(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let graph = barkcli_core::brain::graph::BrainGraph::load(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let node = graph
        .node(&id)
        .ok_or_else(|| ServerError::bad(format!("node not found: {}", id)))?;
    let neighbors = graph.neighbors(&id);
    Ok(Json(serde_json::json!({ "node": node, "neighbors": neighbors })))
}

#[derive(serde::Serialize)]
pub(crate) struct MemoryStatsResponse {
    total: usize,
    by_tier: std::collections::HashMap<String, usize>,
    facts: usize,
}

pub(crate) async fn memory_stats_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<MemoryStatsResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let mut by_tier = std::collections::HashMap::new();
    for tier in &[MemoryTier::Working, MemoryTier::ShortTerm, MemoryTier::LongTerm, MemoryTier::External] {
        let count = store.by_tier(*tier).len();
        by_tier.insert(tier.display_name().to_string(), count);
    }

    Ok(Json(MemoryStatsResponse {
        total: store.len(),
        by_tier,
        facts: store.memory.project_facts.len(),
    }))
}

#[derive(Deserialize)]
pub(crate) struct AddFactRequest {
    fact: String,
    category: Option<String>,
    confidence: Option<f32>,
    sources: Option<Vec<String>>,
}

pub(crate) async fn add_fact_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
    Json(req): Json<AddFactRequest>,
) -> Result<Json<ProjectFact>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let fact = ProjectFact {
        fact: req.fact,
        category: req.category.unwrap_or_else(|| "convention".into()),
        confidence: req.confidence.unwrap_or(0.8),
        sources: req.sources.unwrap_or_default(),
        created_at: chrono::Utc::now(),
    };

    store.add_fact(fact.clone());
    store.save().map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(fact))
}

#[derive(Deserialize)]
pub(crate) struct FactsQuery {
    name: Option<String>,
    category: Option<String>,
}

#[derive(serde::Serialize)]
pub(crate) struct FactsListResponse {
    facts: Vec<ProjectFact>,
}

pub(crate) async fn list_facts_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<FactsQuery>,
) -> Result<Json<FactsListResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let store = MemoryStore::open(&board_name).map_err(|e| ServerError::internal(e.to_string()))?;

    let facts = if let Some(ref cat) = query.category {
        store.facts_by_category(cat).into_iter().cloned().collect()
    } else {
        store.memory.project_facts.clone()
    };

    Ok(Json(FactsListResponse { facts }))
}

// ── Mind & Skills handlers (SPEC-004 R2) ─────────────────────────────────────

pub(crate) async fn mind_snapshot_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let snap = barkcli_core::mind::snapshot::build(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(&snap).map_err(|e| ServerError::internal(e.to_string()))?))
}

pub(crate) async fn mind_digest_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let snap = barkcli_core::mind::snapshot::build(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let digest = barkcli_core::mind::digest::render(&snap);
    Ok(Json(serde_json::json!({"board": board_name, "digest": digest, "snapshot": snap})))
}

#[derive(Deserialize)]
pub(crate) struct ContextPreviewRequest {
    card_id: String,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    permission_mode: Option<String>,
    #[serde(default)]
    skills: Vec<String>,
    #[serde(default)]
    budget_tokens: Option<usize>,
}

pub(crate) async fn context_preview_handler(
    State(state): State<Arc<AppState>>,
    Query(params): Query<BoardQuery>,
    Json(req): Json<ContextPreviewRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, params.name)?;
    let board = barkcli_core::storage::board_file::read_board(&board_name)
        .map_err(|e| ServerError::bad(format!("board could not be read: {e}")))?;
    let card = board
        .cards
        .iter()
        .find(|card| card.id == req.card_id)
        .cloned()
        .ok_or_else(|| ServerError::bad(format!("card '{}' not found", req.card_id)))?;
    let engine = barkcli_core::context::ContextEngine::from_project(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let pack = engine
        .compile(&barkcli_core::context::CompileRequest {
            thread_id: card.id.clone(),
            card_id: card.id.clone(),
            card,
            run_id: None,
            role: req.role,
            provider: req.provider.unwrap_or_else(|| "opencode".into()),
            permission_mode: req.permission_mode.unwrap_or_else(|| "auto".into()),
            extra_prompt: req.prompt,
            explicit_skills: req.skills,
            budget_tokens: req.budget_tokens,
        })
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(pack).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}

#[derive(Deserialize)]
pub(crate) struct RepoTreeQuery {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    depth: Option<usize>,
}

pub(crate) async fn repo_tree_handler(
    Query(query): Query<RepoTreeQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::repo::project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let entries = barkcli_core::repo::list_tree(
        &root,
        query.path.as_deref().unwrap_or("."),
        query.depth.unwrap_or(4),
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({ "root": root, "entries": entries })))
}

#[derive(Deserialize)]
pub(crate) struct RepoFileQuery {
    path: String,
    #[serde(default)]
    max_bytes: Option<usize>,
}

pub(crate) async fn repo_file_handler(
    Query(query): Query<RepoFileQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::repo::project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let file = barkcli_core::repo::read_file(
        &root,
        &query.path,
        query.max_bytes.unwrap_or(200_000).clamp(1024, 2_000_000),
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(
        serde_json::to_value(file).unwrap_or_else(|_| serde_json::json!(null)),
    ))
}
