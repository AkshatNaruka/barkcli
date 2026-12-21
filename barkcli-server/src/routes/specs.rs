//! `specs` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Specs Handlers ──

#[derive(Deserialize)]
pub(crate) struct SpecsQuery {
    name: Option<String>,
}

#[derive(serde::Serialize)]
pub(crate) struct SpecsListResponse {
    specs: Vec<Spec>,
}

pub(crate) async fn list_specs_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SpecsQuery>,
) -> Result<Json<SpecsListResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let specs = barkcli_core::storage::specs::read_specs(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(SpecsListResponse { specs }))
}

#[derive(Deserialize)]
pub(crate) struct CreateSpecRequest {
    title: String,
    description: Option<String>,
    priority: Option<String>,
    tags: Option<Vec<String>>,
}

pub(crate) async fn create_spec_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SpecsQuery>,
    Json(req): Json<CreateSpecRequest>,
) -> Result<Json<Spec>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let id = barkcli_core::util::slug::to_slug(&req.title);
    let mut spec = Spec::new(&id, &req.title);
    if let Some(desc) = req.description {
        spec.description = Some(desc);
    }
    if let Some(p) = req.priority {
        spec.priority = p;
    }
    if let Some(tags) = req.tags {
        spec.tags = tags;
    }

    barkcli_core::storage::specs::upsert_spec(&board_name, spec.clone())
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(spec))
}

pub(crate) async fn get_spec_handler(
    State(state): State<Arc<AppState>>,
    Path(spec_id): Path<String>,
    Query(query): Query<SpecsQuery>,
) -> Result<Json<Spec>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    barkcli_core::storage::specs::get_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .map(Json)
        .ok_or_else(|| ServerError::bad(format!("spec '{}' not found", spec_id)))
}

#[derive(Deserialize)]
pub(crate) struct UpdateSpecRequest {
    status: Option<String>,
    priority: Option<String>,
    description: Option<String>,
    title: Option<String>,
}

pub(crate) async fn update_spec_handler(
    State(state): State<Arc<AppState>>,
    Path(spec_id): Path<String>,
    Query(query): Query<SpecsQuery>,
    Json(req): Json<UpdateSpecRequest>,
) -> Result<Json<Spec>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut spec = barkcli_core::storage::specs::get_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad(format!("spec '{}' not found", spec_id)))?;

    if let Some(s) = req.status {
        spec.status = SpecStatus::parse(&s).ok_or_else(|| ServerError::bad(format!("invalid status: {}", s)))?;
    }
    if let Some(p) = req.priority {
        spec.priority = p;
    }
    if let Some(d) = req.description {
        spec.description = Some(d);
    }
    if let Some(t) = req.title {
        spec.title = t;
    }
    spec.updated_at = chrono::Utc::now();

    barkcli_core::storage::specs::upsert_spec(&board_name, spec.clone())
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(spec))
}

pub(crate) async fn delete_spec_handler(
    State(state): State<Arc<AppState>>,
    Path(spec_id): Path<String>,
    Query(query): Query<SpecsQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let removed = barkcli_core::storage::specs::remove_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({ "deleted": removed })))
}

#[derive(Deserialize)]
pub(crate) struct AddRequirementRequest {
    title: String,
    description: Option<String>,
    acceptance_criteria: Option<Vec<String>>,
}

pub(crate) async fn add_requirement_handler(
    State(state): State<Arc<AppState>>,
    Path(spec_id): Path<String>,
    Query(query): Query<SpecsQuery>,
    Json(req): Json<AddRequirementRequest>,
) -> Result<Json<Requirement>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut spec = barkcli_core::storage::specs::get_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad(format!("spec '{}' not found", spec_id)))?;

    let req_id = format!("req-{}", barkcli_core::util::slug::to_slug(&req.title));
    let mut requirement = Requirement::new(&req_id, &req.title);
    if let Some(desc) = req.description {
        requirement.description = Some(desc);
    }
    if let Some(ac) = req.acceptance_criteria {
        requirement.acceptance_criteria = ac;
    }

    if !spec.add_requirement(requirement.clone()) {
        return Err(ServerError::bad(format!("requirement '{}' already exists", req_id)));
    }

    barkcli_core::storage::specs::upsert_spec(&board_name, spec)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(requirement))
}

#[derive(Deserialize)]
pub(crate) struct UpdateRequirementRequest {
    status: Option<String>,
    title: Option<String>,
    description: Option<String>,
}

pub(crate) async fn update_requirement_handler(
    State(state): State<Arc<AppState>>,
    Path((spec_id, req_id)): Path<(String, String)>,
    Query(query): Query<SpecsQuery>,
    Json(req): Json<UpdateRequirementRequest>,
) -> Result<Json<Requirement>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let mut spec = barkcli_core::storage::specs::get_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad(format!("spec '{}' not found", spec_id)))?;

    let requirement = spec
        .get_requirement_mut(&req_id)
        .ok_or_else(|| ServerError::bad(format!("requirement '{}' not found", req_id)))?;

    if let Some(s) = req.status {
        requirement.status = RequirementStatus::parse(&s)
            .ok_or_else(|| ServerError::bad(format!("invalid status: {}", s)))?;
    }
    if let Some(t) = req.title {
        requirement.title = t;
    }
    if let Some(d) = req.description {
        requirement.description = Some(d);
    }
    requirement.updated_at = chrono::Utc::now();

    let result = requirement.clone();

    barkcli_core::storage::specs::upsert_spec(&board_name, spec)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(result))
}

#[derive(serde::Serialize)]
pub(crate) struct TraceResponse {
    spec_id: String,
    title: String,
    requirements: Vec<TraceRequirement>,
}

#[derive(serde::Serialize)]
pub(crate) struct TraceRequirement {
    id: String,
    title: String,
    status: String,
    linked_code: Vec<String>,
    linked_tests: Vec<String>,
    linked_tasks: Vec<String>,
    stale: bool,
    stale_reason: Option<String>,
}

pub(crate) async fn trace_spec_handler(
    State(state): State<Arc<AppState>>,
    Path(spec_id): Path<String>,
    Query(query): Query<SpecsQuery>,
) -> Result<Json<TraceResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let spec = barkcli_core::storage::specs::get_spec(&board_name, &spec_id)
        .map_err(|e| ServerError::internal(e.to_string()))?
        .ok_or_else(|| ServerError::bad(format!("spec '{}' not found", spec_id)))?;

    let requirements = spec.requirements.iter().map(|r| TraceRequirement {
        id: r.id.clone(),
        title: r.title.clone(),
        status: format!("{:?}", r.status),
        linked_code: r.linked_code.clone(),
        linked_tests: r.linked_tests.clone(),
        linked_tasks: r.linked_tasks.clone(),
        stale: r.stale,
        stale_reason: r.stale_reason.clone(),
    }).collect();

    Ok(Json(TraceResponse {
        spec_id: spec.id,
        title: spec.title,
        requirements,
    }))
}

#[derive(serde::Serialize)]
pub(crate) struct CoverageResponse {
    total_requirements: usize,
    implemented: usize,
    verified: usize,
    stale: usize,
    coverage_percent: f64,
}

pub(crate) async fn specs_coverage_handler(
    State(state): State<Arc<AppState>>,
    Query(query): Query<SpecsQuery>,
) -> Result<Json<CoverageResponse>, ServerError> {
    let board_name = resolve_board_name(&state, query.name)?;
    let cov = barkcli_core::storage::specs::calculate_coverage(&board_name)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    Ok(Json(CoverageResponse {
        total_requirements: cov.total_requirements,
        implemented: cov.implemented,
        verified: cov.verified,
        stale: cov.stale,
        coverage_percent: cov.coverage_percent,
    }))
}

#[derive(Deserialize)]
pub(crate) struct ScanStaleRequest {
    name: Option<String>,
    modified_files: Vec<String>,
}

pub(crate) async fn scan_stale_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ScanStaleRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let board_name = resolve_board_name(&state, req.name)?;
    let stale_updates = barkcli_core::storage::specs::mark_stale_requirements(&board_name, &req.modified_files)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "stale_count": stale_updates.len(),
        "updates": stale_updates.into_iter().map(|(s, r, reason)| {
            serde_json::json!({ "spec_id": s, "req_id": r, "reason": reason })
        }).collect::<Vec<_>>(),
    })))
}

pub(crate) fn skill_json(skill: &barkcli_core::skills::Skill, include_content: bool) -> serde_json::Value {
    let mut value = serde_json::json!({
        "id": skill.id,
        "name": skill.name,
        "description": skill.description,
        "triggers": skill.triggers,
        "source": skill.source.to_string(),
        "enabled": skill.enabled,
        "always": skill.always,
    });
    if include_content {
        value["content"] = serde_json::Value::String(skill.content.clone());
    }
    value
}

pub(crate) async fn list_skills_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let reg = barkcli_core::skills::SkillRegistry::load_all(None)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let skills: Vec<serde_json::Value> = reg.skills.iter().map(|s| skill_json(s, false)).collect();
    Ok(Json(serde_json::json!({ "skills": skills })))
}

pub(crate) async fn get_skill_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let reg = barkcli_core::skills::SkillRegistry::load_all(None)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let skill = reg
        .get(&id)
        .ok_or_else(|| ServerError::bad(format!("skill '{}' not found", id)))?;
    Ok(Json(skill_json(skill, true)))
}

#[derive(Deserialize)]
pub(crate) struct CreateSkillBody {
    id: Option<String>,
    name: String,
    description: Option<String>,
    triggers: Option<Vec<String>>,
    content: String,
}

pub(crate) async fn create_skill_handler(
    Json(body): Json<CreateSkillBody>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let skill = barkcli_core::skills::manage::create_project_skill(
        body.id.as_deref(),
        &body.name,
        body.description.as_deref().unwrap_or(""),
        &body.triggers.unwrap_or_default(),
        &body.content,
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;

    Ok(Json(serde_json::json!({ "skill": skill_json(&skill, true) })))
}

#[derive(Deserialize)]
pub(crate) struct UpdateSkillBody {
    enabled: bool,
}

pub(crate) async fn update_skill_handler(
    Path(id): Path<String>,
    Json(body): Json<UpdateSkillBody>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let reg = barkcli_core::skills::SkillRegistry::load_all(None)
        .map_err(|e| ServerError::internal(e.to_string()))?;
    if reg.get(&id).is_none() {
        return Err(ServerError::bad(format!("skill '{}' not found", id)));
    }

    barkcli_core::skills::manage::set_enabled(&id, body.enabled)
        .map_err(|e| ServerError::internal(e.to_string()))?;

    Ok(Json(serde_json::json!({ "id": id, "enabled": body.enabled })))
}

pub(crate) async fn delete_skill_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    barkcli_core::skills::manage::delete_project_skill(&id)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": id })))
}

#[derive(Deserialize)]
pub(crate) struct InstallSkillsBody {
    source: String,
    dir: Option<String>,
}

pub(crate) async fn install_skills_handler(
    Json(body): Json<InstallSkillsBody>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let source = body.source.trim().to_string();
    if source.is_empty() {
        return Err(ServerError::bad("a git URL, owner/repo, or local path is required"));
    }
    let dir = match body
        .dir
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
    {
        Some(sub) => Some(
            barkcli_core::repo::normalize_relative(&sub)
                .map_err(|_| ServerError::bad("skill directory is outside the allowed source directory"))?,
        ),
        None => None,
    };

    let result = tokio::task::spawn_blocking(move || {
        barkcli_core::skills::install::install_from_source_confined(&source, dir.as_deref())
    })
    .await
    .map_err(|e| ServerError::internal(e.to_string()))?
    .map_err(|e| ServerError::bad(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "source": result.source,
        "rev": result.rev,
        "installed": result.installed,
        "updated": result.updated,
    })))
}

#[derive(Deserialize)]
pub(crate) struct SearchSkillsQuery {
    q: Option<String>,
    category: Option<String>,
}

pub(crate) async fn remote_skills_handler(
    Query(query): Query<SearchSkillsQuery>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let skills = barkcli_core::skills::skills_sh::search_skills_sh(
        query.q.as_deref(),
        query.category.as_deref(),
    );
    Ok(Json(serde_json::json!({ "skills": skills })))
}

pub(crate) async fn remote_skill_preview_handler(
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let preview = barkcli_core::skills::skills_sh::get_skill_preview(&id)
        .ok_or_else(|| ServerError::bad("remote skill not found"))?;
    Ok(Json(serde_json::json!({ "preview": preview })))
}

#[derive(Deserialize)]
pub(crate) struct ImportRemoteSkillBody {
    id: String,
}

pub(crate) async fn import_remote_skill_handler(
    Json(body): Json<ImportRemoteSkillBody>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let preview = barkcli_core::skills::skills_sh::get_skill_preview(&body.id)
        .ok_or_else(|| ServerError::bad("remote skill not found"))?;

    let result = tokio::task::spawn_blocking(move || {
        barkcli_core::skills::install::install_remote_skill(&preview.skill)
    })
    .await
    .map_err(|e| ServerError::internal(e.to_string()))?
    .map_err(|e| ServerError::bad(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "source": result.source,
        "rev": result.rev,
        "installed": result.installed,
        "updated": result.updated,
    })))
}

pub(crate) async fn discover_skills_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let skills = barkcli_core::skills::discover::discover(&root);
    Ok(Json(serde_json::json!({ "skills": skills })))
}

#[derive(Deserialize)]
pub(crate) struct ImportDiscoveredSkillRequest {
    path: String,
}

pub(crate) async fn import_discovered_skill_handler(
    Json(body): Json<ImportDiscoveredSkillRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let imported = barkcli_core::skills::discover::import(&root, std::path::Path::new(&body.path))
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({ "imported": imported })))
}
