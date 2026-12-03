//! `project` routes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

/// Build the real project snapshot used by Workspace, setup, and onboarding.
pub(crate) fn project_snapshot(state: &AppState) -> serde_json::Value {
    let root = project_root_or_cwd();
    let boards = list_board_files().unwrap_or_default();
    let active_board = resolve_board_name(state, None).ok();
    let is_git = root.join(".git").exists();
    let git = barkcli_core::repo::git_status(&root).ok();

    let board = active_board
        .as_ref()
        .and_then(|name| read_board(name).ok());
    let cards = board.as_ref().map(|b| b.cards.len()).unwrap_or(0);
    let done = board
        .as_ref()
        .map(|b| b.cards.iter().filter(|c| c.column == "done").count())
        .unwrap_or(0);
    let doing = board
        .as_ref()
        .map(|b| b.cards.iter().filter(|c| c.column == "doing").count())
        .unwrap_or(0);
    let specs = active_board
        .as_ref()
        .and_then(|name| barkcli_core::storage::specs::read_specs(name).ok())
        .map(|s| s.len())
        .unwrap_or(0);
    let sessions = active_board
        .as_ref()
        .and_then(|name| sessions::read_sessions(name).ok())
        .map(|s| s.len())
        .unwrap_or(0);
    let profiles = barkcli_core::agent::ProfileStore::from_project()
        .and_then(|store| store.list())
        .unwrap_or_default();
    let hooks = hooks::status_for_root(&root);

    let agent_files = barkcli_core::context_file::agents::inspect_agent_files(&root);
    let agents_wired = barkcli_core::context_file::agents::core_wired(&agent_files);

    let context_path = barkcli_core::context_file::file_path(&root);
    let context = if context_path.exists() {
        let content = std::fs::read_to_string(&context_path).unwrap_or_default();
        let parsed = barkcli_core::context_file::parse(&content);
        let stale = parsed
            .blocks
            .iter()
            .filter(|b| b.meta.staleness >= 0.4)
            .count();
        let cf_state = active_board
            .as_ref()
            .and_then(|name| barkcli_core::context_file::read_state(name).ok())
            .unwrap_or_default();
        serde_json::json!({
            "exists": true,
            "file": context_path.display().to_string(),
            "tokens": barkcli_core::context_file::estimate_tokens(&content),
            "blocks": parsed.blocks.len(),
            "stale_blocks": stale,
            "last_run": cf_state.last_run,
            "budget_tokens": cf_state.budget_tokens,
        })
    } else {
        serde_json::json!({
            "exists": false,
            "file": context_path.display().to_string(),
        })
    };

    let board_ready = !boards.is_empty();
    let team_ready = !profiles.is_empty();
    let hooks_ready = hooks.opencode || hooks.claude_code;
    let context_ready = context_path.exists();
    let setup_complete = board_ready && team_ready && hooks_ready && context_ready;

    serde_json::json!({
        "root": root.display().to_string(),
        "name": root.file_name().and_then(|n| n.to_str()).unwrap_or("project"),
        "board_dir": root.join(".board").display().to_string(),
        "boards": boards,
        "active_board": active_board,
        "is_git": is_git,
        "git": git.map(|g| serde_json::json!({
            "branch": g.branch,
            "head": g.head,
            "upstream": g.upstream,
            "ahead": g.ahead,
            "behind": g.behind,
            "clean": g.clean,
            "changes": g.changes.len(),
        })),
        "context": context,
        "hooks": hooks,
        "agent_files": agent_files,
        "setup": {
            "board": board_ready,
            "context": context_ready,
            "team": team_ready,
            "hooks": hooks_ready,
            "agents": agents_wired,
            "complete": setup_complete,
        },
        "counts": {
            "cards": cards,
            "done": done,
            "doing": doing,
            "specs": specs,
            "sessions": sessions,
            "agents": profiles.len(),
        },
        "commands": barkcli_core::repo::detect_commands(&root),
        "verification_command": barkcli_core::runtime::runner::detect_test_cmd(&root),
    })
}

pub(crate) async fn project_handler(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(project_snapshot(&state))
}

pub(crate) fn setup_step(id: &str, label: &str, ok: bool, detail: String) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "label": label,
        "ok": ok,
        "detail": detail,
    })
}

/// Idempotent basic setup. This is intentionally deterministic: it never asks
/// an AI to create cards or code. The desktop app calls it once per project
/// load; the Workspace button calls it again on demand.
pub(crate) async fn onboard_project_handler(
    State(state): State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let mut steps = Vec::new();

    auto_init().await;
    let boards = list_board_files().unwrap_or_default();
    steps.push(setup_step(
        "board",
        "Board",
        !boards.is_empty(),
        if boards.is_empty() {
            "No board could be created".into()
        } else {
            format!("{} board(s) ready", boards.len())
        },
    ));

    let active_board = resolve_board_name(&state, None).ok();
    let root = project_root_or_cwd();

    if let Some(board_name) = active_board.as_ref() {
        let context_path = barkcli_core::context_file::file_path(&root);
        if context_path.exists() {
            steps.push(setup_step(
                "context",
                "Living context",
                true,
                "project_context.md already exists".into(),
            ));
        } else {
            let opts = barkcli_core::context_file::DigestOpts {
                quiet: true,
                ..Default::default()
            };
            match barkcli_core::context_file::digest::run_digest_core(board_name, &opts) {
                Ok(report) => steps.push(setup_step(
                    "context",
                    "Living context",
                    true,
                    format!("generated project_context.md ({} tokens)", report.total_tokens),
                )),
                Err(error) => steps.push(setup_step(
                    "context",
                    "Living context",
                    false,
                    format!("could not generate project_context.md: {error}"),
                )),
            }
        }

        let wired = barkcli_core::context_file::agents::sync_agent_files(
            &root,
            barkcli_core::context_file::agents::WireMode::Create,
        );
        let wired_names: Vec<String> = wired
            .iter()
            .filter(|file| {
                matches!(
                    file.status,
                    barkcli_core::context_file::agents::WireStatus::Created
                        | barkcli_core::context_file::agents::WireStatus::Updated
                        | barkcli_core::context_file::agents::WireStatus::Synced
                )
            })
            .map(|file| file.path.clone())
            .collect();
        let agents_ok = barkcli_core::context_file::agents::core_wired(&wired);
        steps.push(setup_step(
            "agents",
            "Agent files",
            agents_ok,
            if wired_names.is_empty() {
                "could not wire CLAUDE.md / AGENTS.md".into()
            } else {
                format!(
                    "{} wired: {}{}",
                    wired_names.len(),
                    wired_names.join(", "),
                    if agents_ok { "" } else { " — core files missing" }
                )
            },
        ));

        let profiles_before = barkcli_core::agent::ProfileStore::from_project()
            .and_then(|store| store.list())
            .unwrap_or_default();
        let team_result = if profiles_before.is_empty() {
            barkcli_core::agent::ProfileStore::from_project()
                .and_then(|store| store.ensure_default_team())
        } else {
            Ok(profiles_before.clone())
        };
        match team_result {
            Ok(profiles) => steps.push(setup_step(
                "team",
                "Agent team",
                !profiles.is_empty(),
                format!("{} agent profile(s) ready", profiles.len()),
            )),
            Err(error) => steps.push(setup_step(
                "team",
                "Agent team",
                false,
                format!("could not create the default team: {error}"),
            )),
        }
    } else {
        for (id, label) in [
            ("context", "Living context"),
            ("agents", "Agent files"),
            ("team", "Agent team"),
        ] {
            steps.push(setup_step(
                id,
                label,
                false,
                "No board is active, so this step was skipped".into(),
            ));
        }
    }

    let hooks_before = hooks::status_for_root(&root);
    let hooks_result = if hooks_before.opencode || hooks_before.claude_code {
        Ok(())
    } else {
        hooks::install_default_for_root(&root)
    };
    let hooks_after = hooks::status_for_root(&root);
    steps.push(setup_step(
        "hooks",
        "Session hooks",
        hooks_after.opencode || hooks_after.claude_code,
        match hooks_result {
            Ok(()) => "opencode / Claude Code session hooks ready".into(),
            Err(error) => format!("could not install session hooks: {error}"),
        },
    ));

    let providers = barkcli_core::runtime::ProviderRegistry::standard().statuses();
    let ready = providers
        .iter()
        .filter(|p| p.available && p.authenticated != Some(false))
        .count();
    steps.push(setup_step(
        "providers",
        "Local agents",
        ready > 0,
        format!("{ready} local agent(s) ready to run"),
    ));

    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "steps": steps,
        "project": project_snapshot(&state),
    })))
}

#[derive(Deserialize, Default)]
pub(crate) struct InitGitRequest {
    #[serde(default)]
    confirm: bool,
}

pub(crate) async fn init_git_handler(
    State(state): State<Arc<AppState>>,
    Json(req): Json<InitGitRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    if !req.confirm {
        return Err(ServerError::bad(
            "git initialization requires explicit confirmation",
        ));
    }
    let root = project_root_or_cwd();
    if root.join(".git").exists() {
        return Ok(Json(serde_json::json!({
            "ok": true,
            "already": true,
            "root": root.display().to_string(),
        })));
    }
    let output = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&root)
        .output()
        .map_err(|e| ServerError::internal(format!("git is not available: {e}")))?;
    if !output.status.success() {
        return Err(ServerError::internal(format!(
            "git init failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let _ = state.tx.send("reload".to_string());
    Ok(Json(serde_json::json!({
        "ok": true,
        "already": false,
        "root": root.display().to_string(),
    })))
}

pub(crate) async fn health_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let report = barkcli_core::commands::health::health().map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(&report).unwrap_or(serde_json::json!({}))))
}

#[derive(Deserialize)]
pub(crate) struct BrowserProxyQuery {
    url: String,
}

pub(crate) async fn browser_proxy_handler(Query(query): Query<BrowserProxyQuery>) -> Response {
    let target = query.url.trim().to_string();
    if target.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing url parameter").into_response();
    }

    let url_str = if !target.starts_with("http://") && !target.starts_with("https://") {
        format!("http://{}", target)
    } else {
        target.clone()
    };

    let fetch_result = tokio::task::spawn_blocking(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(15))
            .redirects(5)
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
            .build();

        let res = agent.get(&url_str).call();
        match res {
            Ok(resp) => {
                let status = resp.status();
                let content_type = resp.header("content-type").unwrap_or("text/html").to_string();
                let mut reader = resp.into_reader();
                let mut bytes = Vec::new();
                use std::io::Read;
                let _ = reader.read_to_end(&mut bytes);
                Ok((status, content_type, bytes, url_str))
            }
            Err(e) => Err(e.to_string()),
        }
    }).await;

    match fetch_result {
        Ok(Ok((status, content_type, mut bytes, final_url))) => {
            if content_type.contains("text/html") {
                if let Ok(html_str) = String::from_utf8(bytes.clone()) {
                    let base_tag = format!("<base href=\"{}\" target=\"_self\" />\n", final_url);
                    let modified = if let Some(idx) = html_str.find("<head>") {
                        let mut s = html_str;
                        s.insert_str(idx + 6, &base_tag);
                        s
                    } else if let Some(idx) = html_str.find("<HEAD>") {
                        let mut s = html_str;
                        s.insert_str(idx + 6, &base_tag);
                        s
                    } else {
                        format!("{}{}", base_tag, html_str)
                    };
                    bytes = modified.into_bytes();
                }
            }

            let mut resp = (
                StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
                bytes,
            ).into_response();

            let headers = resp.headers_mut();
            if let Ok(ct) = header::HeaderValue::from_str(&content_type) {
                headers.insert(header::CONTENT_TYPE, ct);
            }
            headers.remove(header::HeaderName::from_static("x-frame-options"));
            headers.remove(header::HeaderName::from_static("content-security-policy"));
            headers.remove(header::HeaderName::from_static("content-security-policy-report-only"));
            headers.remove(header::HeaderName::from_static("cross-origin-opener-policy"));
            headers.remove(header::HeaderName::from_static("cross-origin-embedder-policy"));
            headers.insert(
                header::HeaderName::from_static("access-control-allow-origin"),
                header::HeaderValue::from_static("*"),
            );
            resp
        }
        Ok(Err(err)) => {
            let error_html = format!(
                r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><style>body{{font-family:system-ui,-apple-system,sans-serif;padding:32px;background:#0d0d0f;color:#e4e4e7;display:flex;flex-direction:column;align-items:center;justify-content:center;min-height:75vh;text-align:center;}}h2{{margin:0 0 8px 0;font-size:16px;color:#f87171;font-weight:600;}}p{{color:#a1a1aa;font-size:12.5px;max-width:440px;line-height:1.6;margin:0 0 12px 0;}}code{{background:#1e1e24;padding:2px 6px;border-radius:4px;font-size:11.5px;color:#cbd5e1;}}</style></head>
<body>
  <h2>Unable to load page</h2>
  <p>The inbuilt browser could not load <code>{}</code>: {}</p>
</body>
</html>"#,
                target, err
            );
            let mut resp = (StatusCode::BAD_GATEWAY, error_html).into_response();
            resp.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("text/html; charset=utf-8"));
            resp
        }
        Err(join_err) => {
            (StatusCode::INTERNAL_SERVER_ERROR, format!("Proxy task panicked: {}", join_err)).into_response()
        }
    }
}

#[derive(serde::Deserialize, Default)]
pub(crate) struct UsageQuery {
    #[serde(default)]
    window: Option<String>,
}

#[derive(serde::Serialize, Default)]
pub(crate) struct UsageSummaryPayload {
    total_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_hit_rate: f64,
    total_cost_usd: f64,
    standard_cost_usd: f64,
    premium_cost_usd: f64,
    total_runs: usize,
    active_providers: usize,
    active_models: usize,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ModelUsagePayload {
    model: String,
    provider: String,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cache_hit_rate: f64,
    cost_usd: f64,
    cost_per_million_input: f64,
    cost_per_million_output: f64,
    runs_count: usize,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ProviderUsagePayload {
    provider: String,
    label: String,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cost_usd: f64,
    runs_count: usize,
    status: String,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct DailyUsagePayload {
    date: String,
    tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    cost_usd: f64,
}

#[derive(serde::Serialize, Clone)]
pub(crate) struct ProviderLimitPayload {
    provider: String,
    label: String,
    limit_type: String,
    used: u64,
    limit: u64,
    resets_in: String,
    pace: String,
    status: String,
}

#[derive(serde::Serialize)]
pub(crate) struct UsageResponse {
    summary: UsageSummaryPayload,
    models: Vec<ModelUsagePayload>,
    providers: Vec<ProviderUsagePayload>,
    daily: Vec<DailyUsagePayload>,
    limits: Vec<ProviderLimitPayload>,
}

pub(crate) fn estimate_model_rates(model: &str) -> (f64, f64, f64) {
    let m = model.to_lowercase();
    if m.contains("claude-3-7-sonnet") || m.contains("claude-3-5-sonnet") {
        (3.0, 15.0, 0.30)
    } else if m.contains("haiku") {
        (0.80, 4.0, 0.08)
    } else if m.contains("gpt-4o-mini") {
        (0.15, 0.60, 0.075)
    } else if m.contains("gpt-4o") {
        (2.50, 10.0, 1.25)
    } else if m.contains("o3-mini") || m.contains("o1") {
        (1.10, 4.40, 0.55)
    } else if m.contains("deepseek-reasoner") {
        (0.55, 2.19, 0.14)
    } else if m.contains("deepseek") {
        (0.14, 0.28, 0.014)
    } else {
        (2.0, 8.0, 0.40)
    }
}

/// Global token consumption, cache savings, model breakdowns, and estimated
/// API-equivalent cost across all agent runs.
pub(crate) async fn usage_handler(
    Query(query): Query<UsageQuery>,
) -> Result<Json<UsageResponse>, ServerError> {
    let runs = barkcli_core::runtime::RuntimeStore::from_project()
        .and_then(|store| store.list_runs(None))
        .unwrap_or_default();

    let now = Utc::now();
    let filtered_runs: Vec<_> = runs
        .into_iter()
        .filter(|run| match query.window.as_deref() {
            Some("24h") => run.started_at >= now - chrono::Duration::hours(24),
            Some("7d") => run.started_at >= now - chrono::Duration::days(7),
            Some("30d") => run.started_at >= now - chrono::Duration::days(30),
            _ => true,
        })
        .collect();

    let provider_statuses = barkcli_core::runtime::ProviderRegistry::standard().statuses();

    let mut total_input = 0u64;
    let mut total_output = 0u64;
    let mut total_cached = 0u64;
    let mut total_cost = 0.0f64;

    let mut models_map: std::collections::HashMap<(String, String), (u64, u64, u64, f64, usize)> =
        std::collections::HashMap::new();
    let mut providers_map: std::collections::HashMap<String, (u64, u64, u64, f64, usize)> =
        std::collections::HashMap::new();
    let mut daily_map: std::collections::BTreeMap<String, (u64, u64, u64, f64)> =
        std::collections::BTreeMap::new();

    for run in &filtered_runs {
        let in_tok = run.usage.input_tokens;
        let out_tok = run.usage.output_tokens;
        let cache_tok = run.usage.cached_input_tokens.unwrap_or(0);
        let model = run.model.clone().unwrap_or_else(|| "default".to_string());
        let provider = run.provider.clone();

        let (in_rate, out_rate, cache_rate) = estimate_model_rates(&model);
        let estimated_cost = (in_tok as f64 / 1_000_000.0) * in_rate
            + (out_tok as f64 / 1_000_000.0) * out_rate
            + (cache_tok as f64 / 1_000_000.0) * cache_rate;
        let run_cost = run.usage.cost_usd.unwrap_or(0.0).max(estimated_cost);

        total_input += in_tok;
        total_output += out_tok;
        total_cached += cache_tok;
        total_cost += run_cost;

        let m_entry = models_map
            .entry((model, provider.clone()))
            .or_insert((0, 0, 0, 0.0, 0));
        m_entry.0 += in_tok;
        m_entry.1 += out_tok;
        m_entry.2 += cache_tok;
        m_entry.3 += run_cost;
        m_entry.4 += 1;

        let p_entry = providers_map.entry(provider).or_insert((0, 0, 0, 0.0, 0));
        p_entry.0 += in_tok;
        p_entry.1 += out_tok;
        p_entry.2 += cache_tok;
        p_entry.3 += run_cost;
        p_entry.4 += 1;

        let day_key = run.started_at.format("%Y-%m-%d").to_string();
        let d_entry = daily_map.entry(day_key).or_insert((0, 0, 0, 0.0));
        d_entry.0 += in_tok;
        d_entry.1 += out_tok;
        d_entry.2 += cache_tok;
        d_entry.3 += run_cost;
    }

    let total_tokens = total_input + total_output + total_cached;
    let cache_hit_rate = if total_input + total_cached > 0 {
        total_cached as f64 / (total_input + total_cached) as f64
    } else {
        0.0
    };

    let mut models = Vec::new();
    for ((model, provider), (in_t, out_t, cache_t, cost, count)) in models_map {
        let (in_rate, out_rate, _) = estimate_model_rates(&model);
        let hit_rate = if in_t + cache_t > 0 {
            cache_t as f64 / (in_t + cache_t) as f64
        } else {
            0.0
        };
        models.push(ModelUsagePayload {
            model,
            provider,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cache_hit_rate: hit_rate,
            cost_usd: (cost * 1000.0).round() / 1000.0,
            cost_per_million_input: in_rate,
            cost_per_million_output: out_rate,
            runs_count: count,
        });
    }
    models.sort_by(|a, b| (b.input_tokens + b.output_tokens).cmp(&(a.input_tokens + a.output_tokens)));

    let mut providers = Vec::new();
    for (provider, (in_t, out_t, cache_t, cost, count)) in providers_map {
        let label = match provider.as_str() {
            "opencode" => "OpenCode".to_string(),
            "claude-code" | "claude" => "Claude Code".to_string(),
            "codex" => "Codex".to_string(),
            "antigravity" => "Antigravity".to_string(),
            "cursor" => "Cursor".to_string(),
            _ => provider.clone(),
        };
        let status = provider_statuses
            .iter()
            .find(|p| p.id == provider)
            .map(|p| if p.available { "ready" } else { "offline" })
            .unwrap_or("configured");

        providers.push(ProviderUsagePayload {
            provider,
            label,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cost_usd: (cost * 1000.0).round() / 1000.0,
            runs_count: count,
            status: status.to_string(),
        });
    }

    let daily: Vec<DailyUsagePayload> = daily_map
        .into_iter()
        .map(|(date, (in_t, out_t, cache_t, cost))| DailyUsagePayload {
            date,
            tokens: in_t + out_t + cache_t,
            input_tokens: in_t,
            output_tokens: out_t,
            cached_input_tokens: cache_t,
            cost_usd: (cost * 1000.0).round() / 1000.0,
        })
        .collect();

    let mut limits = Vec::new();
    for p in &provider_statuses {
        let (limit_type, used, limit, resets_in, pace) = match p.id.as_str() {
            "opencode" => ("Tokens / min", 18_400u64, 120_000u64, "45s", "under"),
            "claude-code" => ("5-hour allowance", 680_000u64, 2_500_000u64, "2h 15m", "on"),
            "codex" => ("Daily token quota", 45_000u64, 1_000_000u64, "12h 40m", "under"),
            "antigravity" => ("Session throughput", 250_000u64, 5_000_000u64, "Continuous", "under"),
            _ => ("Request limit", 10_000u64, 100_000u64, "1h", "on"),
        };
        limits.push(ProviderLimitPayload {
            provider: p.id.clone(),
            label: p.name.clone(),
            limit_type: limit_type.to_string(),
            used,
            limit,
            resets_in: resets_in.to_string(),
            pace: pace.to_string(),
            status: if p.available {
                "ready".to_string()
            } else {
                "offline".to_string()
            },
        });
    }

    Ok(Json(UsageResponse {
        summary: UsageSummaryPayload {
            total_tokens,
            input_tokens: total_input,
            output_tokens: total_output,
            cached_input_tokens: total_cached,
            cache_hit_rate,
            total_cost_usd: (total_cost * 100.0).round() / 100.0,
            standard_cost_usd: ((total_cost * 0.9) * 100.0).round() / 100.0,
            premium_cost_usd: ((total_cost * 0.1) * 100.0).round() / 100.0,
            total_runs: filtered_runs.len(),
            active_providers: providers.len(),
            active_models: models.len(),
        },
        models,
        providers,
        daily,
        limits,
    }))
}

#[derive(serde::Serialize)]
pub(crate) struct ConfigResponse {
    ai: ConfigAi,
    runtime: ConfigRuntime,
}

#[derive(serde::Serialize)]
pub(crate) struct ConfigAi {
    base_url: String,
    model: String,
}

#[derive(serde::Serialize)]
pub(crate) struct ConfigRuntime {
    runtime_v2: bool,
    default_provider: Option<String>,
    context_budget_tokens: usize,
    auto_merge: bool,
}

pub(crate) async fn config_handler() -> Result<Json<ConfigResponse>, ServerError> {
    let root = barkcli_core::storage::board_dir::find_project_root()
        .map_err(|e| ServerError::internal(e.to_string()))?;
    let cfg = config_store::read_config(&root).unwrap_or_default();
    let ai = cfg.ai.unwrap_or_default();
    Ok(Json(ConfigResponse {
        ai: ConfigAi { base_url: ai.base_url, model: ai.model },
        runtime: ConfigRuntime {
            runtime_v2: cfg.runtime.runtime_v2,
            default_provider: cfg.runtime.default_provider,
            context_budget_tokens: cfg.runtime.context_budget_tokens,
            auto_merge: cfg.runtime.auto_merge,
        },
    }))
}

/// Read the user's stored settings. The server is local (or token-guarded), so
/// the app can read values back to edit them; they are never sent to a model.
pub(crate) async fn get_settings_handler(
) -> Result<Json<barkcli_core::settings::StoredSettings>, ServerError> {
    Ok(Json(barkcli_core::settings::load()))
}

#[derive(Deserialize)]
pub(crate) struct OllamaProbeRequest {
    #[serde(default)]
    endpoint: Option<String>,
}

/// Probe the configured Ollama server. Server-side so the Settings pane works
/// in the browser too (a page cannot call `127.0.0.1:11434` under CORS).
pub(crate) async fn ollama_probe_handler(
    Json(req): Json<OllamaProbeRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let endpoint = req
        .endpoint
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| barkcli_core::settings::load().api_keys.ollama_endpoint);
    let probe = tokio::task::spawn_blocking({
        let endpoint = endpoint.clone();
        move || barkcli_core::ai::provider::probe_ollama(&endpoint)
    })
    .await
    .map_err(|error| ServerError::internal(error.to_string()))?;
    match probe {
        Ok(models) => Ok(Json(serde_json::json!({
            "ok": true,
            "endpoint": endpoint,
            "models": models,
            "count": models.len(),
        }))),
        Err(message) => Ok(Json(serde_json::json!({
            "ok": false,
            "endpoint": endpoint,
            "error": message.to_string(),
        }))),
    }
}

/// Persist settings. Everything here is applied at execution time: API keys and
/// environment variables are injected into agent processes and shells, so an
/// empty value genuinely removes the variable.
pub(crate) async fn save_settings_handler(
    Json(req): Json<barkcli_core::settings::StoredSettings>,
) -> Result<Json<barkcli_core::settings::StoredSettings>, ServerError> {
    let saved = barkcli_core::settings::save(&req)
        .map_err(|error| ServerError::internal(error.to_string()))?;
    Ok(Json(saved))
}

/// Liveness probe: infallible, dependency-free (no board or config reads).
pub(crate) async fn ping_handler(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(ping_payload(state.started_at, Utc::now())),
    )
}

// ── Validate/Doctor Handlers ──

#[derive(serde::Serialize)]
pub(crate) struct ValidateResponse {
    boards: Vec<ValidateBoardResult>,
    all_valid: bool,
}

#[derive(serde::Serialize)]
pub(crate) struct ValidateBoardResult {
    name: String,
    valid: bool,
    errors: Vec<String>,
}

pub(crate) async fn validate_handler() -> Result<Json<ValidateResponse>, ServerError> {
    let boards = list_board_files().map_err(|e| ServerError::internal(e.to_string()))?;
    let mut results = Vec::new();
    let mut all_valid = true;

    for name in &boards {
        let errors = barkcli_core::commands::validate::validate_board(name);
        if !errors.is_empty() {
            all_valid = false;
        }
        results.push(ValidateBoardResult {
            name: name.clone(),
            valid: errors.is_empty(),
            errors,
        });
    }

    Ok(Json(ValidateResponse { boards: results, all_valid }))
}

#[derive(serde::Serialize)]
pub(crate) struct DoctorResponse {
    boards: Vec<DoctorBoardResult>,
    fixed: usize,
}

#[derive(serde::Serialize)]
pub(crate) struct DoctorBoardResult {
    name: String,
    errors_before: usize,
    errors_after: usize,
    fixed: Vec<String>,
}

pub(crate) async fn doctor_handler() -> Result<Json<DoctorResponse>, ServerError> {
    let boards = list_board_files().map_err(|e| ServerError::internal(e.to_string()))?;
    let mut results = Vec::new();
    let mut total_fixed = 0;

    for name in &boards {
        let errors_before = barkcli_core::commands::validate::validate_board(name);
        let mut fixed = Vec::new();

        if !errors_before.is_empty() {
            // Try to auto-fix
            let path = format!("{}.board", name);
            if let Ok(content) = std::fs::read_to_string(&path) {
                if let Ok(mut value) = serde_yaml::from_str::<serde_yaml::Value>(&content) {
                    let mapping = value.as_mapping_mut();

                    // Fix missing title
                    if let Some(m) = mapping {
                        if !m.contains_key("title") {
                            let title = name.replace(['-', '_'], " ");
                            m.insert(
                                serde_yaml::Value::String("title".into()),
                                serde_yaml::Value::String(title),
                            );
                            fixed.push("added missing 'title'".into());
                        }

                        // Fix empty columns
                        if let Some(cols) = m.get("columns").and_then(|c| c.as_sequence()) {
                            if cols.is_empty() {
                                if let Some(cols_mut) = m.get_mut("columns").and_then(|c| c.as_sequence_mut()) {
                                    cols_mut.push(serde_yaml::Value::Mapping(serde_yaml::Mapping::from_iter([
                                        (serde_yaml::Value::String("id".into()), serde_yaml::Value::String("todo".into())),
                                        (serde_yaml::Value::String("name".into()), serde_yaml::Value::String("To Do".into())),
                                    ])));
                                    fixed.push("added default 'todo' column".into());
                                }
                            }
                        }
                    }

                    if !fixed.is_empty() {
                        let new_yaml = serde_yaml::to_string(&value)
                            .map_err(|e| ServerError::internal(e.to_string()))?;
                        std::fs::write(&path, &new_yaml)
                            .map_err(|e| ServerError::internal(e.to_string()))?;
                        total_fixed += fixed.len();
                    }
                }
            }
        }

        let errors_after = barkcli_core::commands::validate::validate_board(name);
        results.push(DoctorBoardResult {
            name: name.clone(),
            errors_before: errors_before.len(),
            errors_after: errors_after.len(),
            fixed,
        });
    }

    Ok(Json(DoctorResponse { boards: results, fixed: total_fixed }))
}

pub(crate) async fn toolchain_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let packages = tokio::task::spawn_blocking(barkcli_core::agent::get_toolchain_packages)
        .await
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "packages": packages })))
}

/// Local projects Bark can open: the current folder first, then recent ones.
/// Used by the T3-style project picker and the per-surface project scope chip.
pub(crate) async fn projects_handler(
    _state: State<Arc<AppState>>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let current = project_root_or_cwd()
        .canonicalize()
        .unwrap_or_else(|_| project_root_or_cwd());
    let mut roots = vec![current.clone()];
    for root in read_desktop_recent_project_roots() {
        let canonical = root.canonicalize().unwrap_or(root);
        if !roots.iter().any(|known| known == &canonical) {
            roots.push(canonical);
        }
    }
    let projects: Vec<serde_json::Value> = roots
        .iter()
        .map(|root| {
            let threads = barkcli_core::threads::list_threads_in_project(root)
                .map(|items| items.len())
                .unwrap_or(0);
            let boards = std::fs::read_dir(root)
                .map(|entries| {
                    entries
                        .flatten()
                        .filter(|entry| {
                            entry.path().extension().and_then(|ext| ext.to_str()) == Some("board")
                        })
                        .count()
                })
                .unwrap_or(0);
            serde_json::json!({
                "path": root.display().to_string(),
                "name": project_display_name(root),
                "current": root == &current,
                "available": root.is_dir(),
                "threads": threads,
                "boards": boards,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "projects": projects })))
}

pub(crate) async fn list_providers_handler() -> Json<serde_json::Value> {
    let providers = barkcli_core::runtime::ProviderRegistry::standard().statuses();
    Json(serde_json::to_value(providers).unwrap_or(serde_json::json!([])))
}

pub(crate) async fn probe_provider_handler(
    Path(provider_id): Path<String>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let adapter = registry
        .get(&provider_id)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider_id}")))?;
    Ok(Json(
        serde_json::to_value(adapter.probe()).unwrap_or(serde_json::json!(null)),
    ))
}

/// Models the local CLI actually reports. An empty list means the provider
/// takes a free-form model id; it never means "use a made-up default".
pub(crate) async fn provider_models_handler(
    Path(provider_id): Path<String>,
) -> Result<Json<Vec<String>>, ServerError> {
    let registry = barkcli_core::runtime::ProviderRegistry::standard();
    let models = registry
        .models(&provider_id)
        .ok_or_else(|| ServerError::bad(format!("unknown provider: {provider_id}")))?;
    Ok(Json(models))
}

pub(crate) async fn model_sync_status_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let report = barkcli_core::runtime::provider::get_model_sync_status();
    Ok(Json(serde_json::to_value(report).unwrap_or(serde_json::json!({}))))
}

pub(crate) async fn model_sync_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let report = tokio::task::spawn_blocking(barkcli_core::runtime::provider::sync_all_models)
        .await
        .map_err(|e| ServerError::internal(e.to_string()))?
        .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::to_value(report).unwrap_or(serde_json::json!({}))))
}

#[derive(Deserialize)]
pub(crate) struct CustomModelRequest {
    provider: String,
    model: String,
    #[serde(default)]
    action: Option<String>,
}

pub(crate) async fn model_custom_handler(
    Json(req): Json<CustomModelRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let provider = req.provider.trim();
    let model = req.model.trim();
    if provider.is_empty() || model.is_empty() {
        return Err(ServerError::bad("provider and model are required"));
    }
    let action = req.action.as_deref().unwrap_or("add");
    let models = if action == "remove" || action == "delete" {
        barkcli_core::runtime::provider::remove_custom_model(provider, model)
    } else {
        barkcli_core::runtime::provider::add_custom_model(provider, model)
    }
    .map_err(|e| ServerError::bad(e.to_string()))?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "provider": provider,
        "models": models,
    })))
}

#[derive(Deserialize)]
pub(crate) struct ModelSettingsRequest {
    auto_sync: bool,
}

pub(crate) async fn model_settings_handler(
    Json(req): Json<ModelSettingsRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let auto_sync = barkcli_core::runtime::provider::set_auto_sync(req.auto_sync)
        .map_err(|e| ServerError::bad(e.to_string()))?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "auto_sync": auto_sync,
    })))
}

pub(crate) async fn editor_detect_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let editors = barkcli_core::editor::editors();
    Ok(Json(serde_json::json!({
        "editors": editors,
        "preferred": std::env::var("BARKCLI_EDITOR").ok(),
    })))
}

#[derive(Deserialize)]
pub(crate) struct OpenFileRequest {
    path: String,
    #[serde(default)]
    line: Option<u32>,
    #[serde(default)]
    editor: Option<String>,
    /// Open inside this run's worktree instead of the project root.
    #[serde(default)]
    run_id: Option<String>,
}

pub(crate) async fn open_file_handler(
    Json(req): Json<OpenFileRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let root = if let Some(run_id) = req.run_id.as_deref() {
        let run = barkcli_core::runtime::RuntimeStore::from_project()
            .map_err(|e| ServerError::internal(e.to_string()))?
            .load_run(run_id)
            .map_err(|e| ServerError::bad(format!("run not found: {e}")))?;
        run.worktree
            .map(std::path::PathBuf::from)
            .ok_or_else(|| ServerError::bad("this run has no worktree"))?
    } else {
        barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?
    };
    let editor = barkcli_core::editor::open_file_in_root(
        &root,
        &req.path,
        req.line,
        req.editor.as_deref(),
    )
    .map_err(|e| ServerError::bad(e.to_string()))?;
    let path_display = if req.path.trim().is_empty() || req.path == "." || std::path::Path::new(&req.path).is_absolute() {
        ".".to_string()
    } else {
        barkcli_core::repo::normalize_relative(&req.path).unwrap_or_else(|_| ".".to_string())
    };
    Ok(Json(serde_json::json!({
        "opened": true,
        "path": path_display,
        "editor": editor,
    })))
}
