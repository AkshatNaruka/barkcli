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
    let output = barkcli_core::util::git::git_command()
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
    pub(crate) url: String,
}

/// Common local dev-server ports (Vite, Next/CRA, Astro, Angular, Django, …).
pub(crate) const DEV_PORTS: &[u16] = &[3000, 3001, 4200, 4321, 5000, 5173, 5174, 8000, 8080, 8888];

/// Ports in `ports` with something accepting TCP connections on 127.0.0.1,
/// excluding `own` (Bark's port).
pub(crate) async fn probe_dev_ports(ports: &[u16], own: Option<u16>) -> Vec<u16> {
    async fn open(addr: std::net::SocketAddr) -> bool {
        let connect = tokio::net::TcpStream::connect(addr);
        matches!(tokio::time::timeout(std::time::Duration::from_millis(250), connect).await, Ok(Ok(_)))
    }
    // IPv4 and IPv6 loopback: Vite on macOS listens on `localhost` → ::1 only.
    let checks = ports.iter().copied().filter(|p| Some(*p) != own).map(|port| async move {
        let (v4, v6) = tokio::join!(
            open(std::net::SocketAddr::from(([127, 0, 0, 1], port))),
            open(std::net::SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)))
        );
        (v4 || v6).then_some(port)
    });
    futures::future::join_all(checks).await.into_iter().flatten().collect()
}

/// `GET /api/dev-servers` — local dev servers the inbuilt browser can open.
pub(crate) async fn dev_servers_handler() -> Json<serde_json::Value> {
    let own = match crate::SERVER_PORT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => None,
        p => Some(p),
    };
    let servers: Vec<serde_json::Value> = probe_dev_ports(DEV_PORTS, own)
        .await
        .into_iter()
        .map(|port| serde_json::json!({ "port": port, "url": format!("http://localhost:{port}") }))
        .collect();
    Json(serde_json::json!({ "servers": servers }))
}

pub(crate) fn escape_html(input: &str) -> String {
    let mut escaped = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#x27;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

const MAX_PROXY_REDIRECTS: usize = 5;

enum ProxyFetchError {
    Blocked(barkcli_core::util::url_guard::UrlValidationError),
    Upstream(String),
}

/// Prepend `http://` only for bare host/host:port inputs without an explicit
/// URI scheme, so non-HTTP(S) schemes like `file://`, `ftp://`, or
/// `javascript:` are passed through to the strict validator and rejected.
fn normalize_proxy_input_url(target: &str) -> String {
    if target.contains("://") {
        return target.to_string();
    }
    if target.starts_with('[') {
        return format!("http://{target}");
    }
    if let Some((_, after_colon)) = target.split_once(':') {
        let port_like = after_colon
            .chars()
            .next()
            .map(|c| c.is_ascii_digit())
            .unwrap_or(false);
        if port_like {
            format!("http://{target}")
        } else {
            target.to_string()
        }
    } else {
        format!("http://{target}")
    }
}

pub(crate) async fn browser_proxy_handler(Query(query): Query<BrowserProxyQuery>) -> Response {
    browser_proxy_with_validator(query, |_hop, raw| {
        barkcli_core::util::url_guard::validate_outbound_url(
            raw,
            barkcli_core::util::url_guard::OutboundPolicy::PublicOnly,
        )
    })
    .await
}

#[cfg(test)]
pub(crate) async fn browser_proxy_handler_with_validator<F>(
    Query(query): Query<BrowserProxyQuery>,
    validate_hop: F,
) -> Response
where
    F: Fn(usize, &str) -> Result<
            barkcli_core::util::url_guard::ValidatedTarget,
            barkcli_core::util::url_guard::UrlValidationError,
        > + Send
        + 'static,
{
    browser_proxy_with_validator(query, validate_hop).await
}

async fn browser_proxy_with_validator<F>(
    query: BrowserProxyQuery,
    validate_hop: F,
) -> Response
where
    F: Fn(usize, &str) -> Result<
            barkcli_core::util::url_guard::ValidatedTarget,
            barkcli_core::util::url_guard::UrlValidationError,
        > + Send
        + 'static,
{
    let target = query.url.trim().to_string();
    if target.is_empty() {
        return (StatusCode::BAD_REQUEST, "Missing url parameter").into_response();
    }

    let initial_url = normalize_proxy_input_url(&target);

    let fetch_result = tokio::task::spawn_blocking(move || {
        let mut current_url = initial_url.clone();
        let mut display_final_url = initial_url;

        for hop in 0..=MAX_PROXY_REDIRECTS {
            let validated = validate_hop(hop, &current_url).map_err(ProxyFetchError::Blocked)?;

            let agent = ureq::AgentBuilder::new()
                .timeout(Duration::from_secs(15))
                .redirects(0)
                .resolver(validated.pinned_resolver())
                .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
                .build();

            let resp = agent
                .get(validated.url.as_str())
                .call()
                .map_err(|e| ProxyFetchError::Upstream(e.to_string()))?;

            let status = resp.status();
            if (300..400).contains(&status) {
                if let Some(location) = resp.header("location") {
                    if hop == MAX_PROXY_REDIRECTS {
                        return Err(ProxyFetchError::Upstream("Too many redirects".into()));
                    }
                    let next_url = barkcli_core::util::url_guard::resolve_redirect_url(
                        &validated.url,
                        location,
                    )
                    .map_err(ProxyFetchError::Blocked)?;
                    current_url = next_url.to_string();
                    display_final_url = current_url.clone();
                    continue;
                }
            }

            let content_type = resp.header("content-type").unwrap_or("text/html").to_string();
            let mut reader = resp.into_reader();
            let mut bytes = Vec::new();
            use std::io::Read;
            let _ = reader.read_to_end(&mut bytes);
            return Ok((status, content_type, bytes, display_final_url));
        }

        Err(ProxyFetchError::Upstream("Too many redirects".into()))
    }).await;

    match fetch_result {
        Ok(Ok((status, content_type, mut bytes, final_url))) => {
            if content_type.contains("text/html") {
                if let Ok(html_str) = String::from_utf8(bytes.clone()) {
                    let base_tag = format!(
                        "<base href=\"{}\" target=\"_self\" />\n",
                        escape_html(&final_url)
                    );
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
            // Proxied pages are served from Bark's own origin. A CSP sandbox
            // without allow-same-origin gives them an opaque origin even when
            // opened outside the iframe, so they cannot call /api/* or read
            // Bark's storage.
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                header::HeaderValue::from_static("sandbox allow-scripts allow-forms allow-popups"),
            );
            resp
        }
        Ok(Err(ProxyFetchError::Blocked(err))) => {
            (StatusCode::BAD_REQUEST, format!("Blocked outbound URL: {err}")).into_response()
        }
        Ok(Err(ProxyFetchError::Upstream(err))) => {
            let escaped_target = escape_html(&target);
            let escaped_err = escape_html(&err);
            let error_html = format!(
                r#"<!DOCTYPE html>
<html>
<head><meta charset="utf-8"><style>body{{font-family:system-ui,-apple-system,sans-serif;padding:32px;background:#0d0d0f;color:#e4e4e7;display:flex;flex-direction:column;align-items:center;justify-content:center;min-height:75vh;text-align:center;}}h2{{margin:0 0 8px 0;font-size:16px;color:#f87171;font-weight:600;}}p{{color:#a1a1aa;font-size:12.5px;max-width:440px;line-height:1.6;margin:0 0 12px 0;}}code{{background:#1e1e24;padding:2px 6px;border-radius:4px;font-size:11.5px;color:#cbd5e1;}}</style></head>
<body>
  <h2>Unable to load page</h2>
  <p>The inbuilt browser could not load <code>{}</code>: {}</p>
</body>
</html>"#,
                escaped_target, escaped_err
            );
            let mut resp = (StatusCode::BAD_GATEWAY, error_html).into_response();
            let headers = resp.headers_mut();
            headers.insert(
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("text/html; charset=utf-8"),
            );
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                header::HeaderValue::from_static("sandbox; default-src 'none'; style-src 'unsafe-inline'"),
            );
            headers.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                header::HeaderValue::from_static("nosniff"),
            );
            resp
        }
        Err(join_err) => {
            (StatusCode::INTERNAL_SERVER_ERROR, format!("Proxy task panicked: {}", join_err)).into_response()
        }
    }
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
    pub(crate) endpoint: Option<String>,
}

/// Probe the configured Ollama server. Server-side so the Settings pane works
/// in the browser too (a page cannot call `127.0.0.1:11434` under CORS).
pub(crate) async fn ollama_probe_handler(
    Json(req): Json<OllamaProbeRequest>,
) -> Result<Json<serde_json::Value>, ServerError> {
    let stored_endpoint = barkcli_core::settings::load().api_keys.ollama_endpoint;
    ollama_probe_with_stored_endpoint(req, &stored_endpoint).await
}

pub(crate) async fn ollama_probe_with_stored_endpoint(
    req: OllamaProbeRequest,
    stored_endpoint: &str,
) -> Result<Json<serde_json::Value>, ServerError> {
    let endpoint = req
        .endpoint
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| stored_endpoint.to_string());

    let stored_endpoint_owned = stored_endpoint.to_string();
    let endpoint_for_validate = endpoint.clone();
    let validated = tokio::task::spawn_blocking(move || {
        let target = barkcli_core::ai::provider::validate_ollama_endpoint(&endpoint_for_validate)
            .map_err(|e| e.to_string())?;
        if !target.is_all_loopback() {
            let configured_host =
                barkcli_core::util::url_guard::parse_http_url(&stored_endpoint_owned)
                    .ok()
                    .and_then(|u| u.host().map(|h| h.to_owned()));
            let requested_host = target.url.host().map(|h| h.to_owned());
            if configured_host.is_none() || configured_host != requested_host {
                return Err(
                    "non-loopback Ollama probe targets must match the host configured in settings"
                        .to_string(),
                );
            }
        }
        Ok(target)
    })
    .await
    .map_err(|error| ServerError::internal(error.to_string()))?
    .map_err(ServerError::bad)?;

    let probe = tokio::task::spawn_blocking(move || {
        barkcli_core::ai::provider::probe_ollama_validated(&validated)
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
    let projects = tokio::task::spawn_blocking(|| {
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
        roots
            .iter()
            .map(|root| {
                let threads = barkcli_core::threads::count_threads_in_project(root).unwrap_or(0);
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
            .collect::<Vec<serde_json::Value>>()
    })
    .await
    .map_err(|e| ServerError::internal(e.to_string()))?;
    Ok(Json(serde_json::json!({ "projects": projects })))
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
        let project_root = barkcli_core::repo::project_root()
            .map_err(|e| ServerError::internal(e.to_string()))?;
        let wt = run
            .worktree
            .ok_or_else(|| ServerError::bad("this run has no worktree"))?;
        barkcli_core::repo::validate_workspace_dir(&project_root, &wt)
            .map_err(|e| ServerError::bad(e.to_string()))?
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
