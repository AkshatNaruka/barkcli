//! HTTP auth middleware: token, origin and route scopes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Security middleware ──

pub(crate) fn scoped(
    scope: AuthScope,
    state: &Arc<AppState>,
    method: axum::routing::MethodRouter<Arc<AppState>>,
) -> axum::routing::MethodRouter<Arc<AppState>> {
    method.layer(
        tower::ServiceBuilder::new()
            .layer(axum::Extension(scope))
            .layer(middleware::from_fn_with_state(state.clone(), auth_layer)),
    )
}

fn is_protected_path(path: &str) -> bool {
    // Static assets (index.html, js, css) are public — the app carries the
    // token on its own /api requests. Protect only data + websocket routes.
    // `/api/ping` is the one public API route: uptime monitors cannot carry a
    // token, and the payload (time, version, uptime) holds no project data.
    // Exact literal, not a prefix, so it cannot widen to `/api/ping/...`.
    path == "/ws" || (path.starts_with("/api/") && path != "/api/ping")
}

fn check_host_and_origin(state: &AppState, req: &Request) -> Result<(), Response> {
    // DNS-rebinding guard: only needed when a server was built without a
    // token (tests/embedded). Production `effective_token` always configures
    // one, including loopback.
    if state.token.is_none() {
        if let Some(host_hdr) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) {
            if !is_allowed_host(host_hdr, &state.host) {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({"error": "request Host does not name this server"})),
                )
                    .into_response());
            }
        }
    }

    // Same-origin check: strictly enforced whenever an Origin header is present
    // to prevent cross-origin drive-by CSRF / execution from malicious sites targeting localhost.
    if let Some(origin) = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let origin_authority = origin
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("");
        let host_hdr = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !origin_authority.is_empty()
            && !host_hdr.is_empty()
            && !is_allowed_origin(origin_authority, host_hdr, &state.host)
        {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "cross-origin request rejected"})),
            )
                .into_response());
        }
    }

    Ok(())
}

/// Outer router middleware: handles the `GET /?token=…` browser cookie
/// bootstrap before static fallback, and rejects unauthenticated or
/// cross-origin requests to protected paths (including unmatched `/api/*`
/// paths such as `/api/ping/extra`) before routing.
pub(crate) async fn bootstrap_layer(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let path = req.uri().path();

    // Browser bootstrap: `GET /?token=…` exchanges the token for an HttpOnly,
    // SameSite=Strict session cookie and redirects to the clean URL so the
    // token never stays in browser history or leaks via Referer. The hash
    // route (`#/chat`) is preserved by the browser across this redirect.
    if path == "/" || path == "/index.html" {
        if let Some(expected) = &state.token {
            if let Some(supplied) = query_token(req.uri().query()) {
                let ok = const_eq(&supplied, expected);
                let mut builder = Response::builder()
                    .status(StatusCode::SEE_OTHER)
                    .header(header::LOCATION, path);
                if ok {
                    builder = builder.header(header::SET_COOKIE, session_cookie(expected));
                }
                return Ok(builder
                    .body(axum::body::Body::empty())
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()));
            }
        }
        return Ok(next.run(req).await);
    }

    if !is_protected_path(path) {
        return Ok(next.run(req).await);
    }

    if query_token(req.uri().query()).is_some() {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "query-string tokens are not accepted; send Authorization: Bearer <token> or open /?token=<token> once in a browser"
            })),
        )
            .into_response());
    }

    if let Some(expected) = &state.token {
        let bearer_ok = req
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .is_some_and(|bearer| const_eq(bearer, expected));
        let cookie_ok = req
            .headers()
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(session_cookie_value)
            .is_some_and(|value| const_eq(&value, expected));
        if !bearer_ok && !cookie_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "unauthorized: missing or invalid token"})),
            )
                .into_response());
        }
    }

    check_host_and_origin(&state, &req)?;

    Ok(next.run(req).await)
}

pub(crate) async fn auth_layer(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let path = req.uri().path();
    let declared_scope = req.extensions().get::<AuthScope>().copied();

    // Browser bootstrap: `GET /?token=…` exchanges the token for an HttpOnly,
    // SameSite=Strict session cookie and redirects to the clean URL so the
    // token never stays in browser history or leaks via Referer. The hash
    // route (`#/chat`) is preserved by the browser across this redirect.
    if path == "/" || path == "/index.html" {
        if let Some(expected) = &state.token {
            if let Some(supplied) = query_token(req.uri().query()) {
                let ok = const_eq(&supplied, expected);
                let mut builder = Response::builder()
                    .status(StatusCode::SEE_OTHER)
                    .header(header::LOCATION, path);
                if ok {
                    builder = builder.header(header::SET_COOKIE, session_cookie(expected));
                }
                return Ok(builder
                    .body(axum::body::Body::empty())
                    .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response()));
            }
        }
        return Ok(next.run(req).await);
    }

    if !is_protected_path(path) {
        // Exact `/api/ping` must also carry `AuthScope::Public` when registered
        // through `scoped(...)` (or no scope on static assets).
        if path == "/api/ping" && matches!(declared_scope, Some(s) if s != AuthScope::Public) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "route is not public"})),
            )
                .into_response());
        }
        return Ok(next.run(req).await);
    }

    // Query-string tokens are never accepted on protected APIs: URLs leak
    // through logs, history and Referer headers. Browsers exchange once at /
    // for a cookie; API clients send Authorization: Bearer.
    if query_token(req.uri().query()).is_some() {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(serde_json::json!({
                "error": "query-string tokens are not accepted; send Authorization: Bearer <token> or open /?token=<token> once in a browser"
            })),
        )
            .into_response());
    }

    let mut bearer_ok = false;
    if let Some(expected) = &state.token {
        if let Some(ah) = req.headers().get(header::AUTHORIZATION) {
            if let Ok(s) = ah.to_str() {
                if let Some(bearer) = s.strip_prefix("Bearer ") {
                    bearer_ok = const_eq(bearer, expected);
                }
            }
        }
        let cookie_ok = req
            .headers()
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .and_then(session_cookie_value)
            .is_some_and(|value| const_eq(&value, expected));
        if !bearer_ok && !cookie_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "unauthorized: missing or invalid token"})),
            )
                .into_response());
        }
    }

    check_host_and_origin(&state, &req)?;

    // Fail-closed: every protected route MUST carry an explicit `AuthScope`
    // extension attached at router registration. Unannotated routes are
    // rejected with HTTP 403 rather than falling back to path heuristics.
    let Some(scope) = declared_scope else {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "route is missing an explicit auth scope"
            })),
        )
            .into_response());
    };

    // Public scope is strictly reserved for exact `/api/ping`.
    if scope == AuthScope::Public {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "route is not public"})),
        )
            .into_response());
    }

    // Exec-scope routes (shell execution, gate checks, settings mutations,
    // hook installation, git mutations) require `Authorization: Bearer` — an
    // ambient browser cookie alone cannot reach them.
    if state.token.is_some() && scope == AuthScope::Exec && !bearer_ok {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({
                "error": "exec-scope route requires Authorization: Bearer <token> (cookie sessions cannot run exec actions)"
            })),
        )
            .into_response());
    }

    Ok(next.run(req).await)
}

pub(crate) const SESSION_COOKIE: &str = "barkcli_session";

pub(crate) fn session_cookie(token: &str) -> String {
    format!(
        "{}={}; Path=/; HttpOnly; SameSite=Strict",
        SESSION_COOKIE, token
    )
}

/// Read the session cookie value from a Cookie header.
pub(crate) fn session_cookie_value(header: &str) -> Option<String> {
    for part in header.split(';') {
        if let Some((name, value)) = part.trim().split_once('=') {
            if name.trim() == SESSION_COOKIE {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

/// Extract a `token` query parameter, if any (percent-decoded).
pub(crate) fn query_token(query: Option<&str>) -> Option<String> {
    let q = query?;
    for pair in q.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "token" {
                return Some(percent_decode(v));
            }
        }
    }
    None
}

pub(crate) fn is_allowed_origin(origin_authority: &str, host_hdr: &str, server_host: &str) -> bool {
    if origin_authority.is_empty() || host_hdr.is_empty() {
        return false;
    }
    if origin_authority == host_hdr {
        return true;
    }
    let (orig_host, orig_port) = split_host_port(origin_authority);
    let (hdr_host, hdr_port) = split_host_port(host_hdr);

    if orig_host == server_host && orig_port == hdr_port {
        return true;
    }

    // Allow loopback host aliases with the same port (e.g. localhost:4321 and 127.0.0.1:4321)
    let is_orig_loopback = orig_host == "localhost" || orig_host == "127.0.0.1" || orig_host == "::1" || orig_host == "[::1]";
    let is_hdr_loopback = hdr_host == "localhost" || hdr_host == "127.0.0.1" || hdr_host == "::1" || hdr_host == "[::1]";

    if is_orig_loopback && is_hdr_loopback {
        return orig_port == hdr_port;
    }

    false
}

/// True when the `Host` header names this server: a loopback name, or the
/// configured bind host when it is a concrete address (not 0.0.0.0 / ::).
pub(crate) fn is_allowed_host(host_hdr: &str, server_host: &str) -> bool {
    let (host, _) = split_host_port(host_hdr.trim());
    let host = host.to_ascii_lowercase();
    if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1") {
        return true;
    }
    let wildcard = matches!(server_host, "0.0.0.0" | "::" | "[::]" | "");
    !wildcard && host == server_host.to_ascii_lowercase()
}

pub(crate) fn split_host_port(authority: &str) -> (&str, Option<&str>) {
    if let Some((h, p)) = authority.rsplit_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    }
}

pub(crate) fn const_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut acc: u8 = 0;
    for (x, y) in a.bytes().zip(b.bytes()) {
        acc |= x ^ y;
    }
    acc == 0
}

pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Explicit per-route scope classification enforced by [`auth_layer`].
/// Every route registered on the server attaches an `AuthScope` extension via
/// [`scoped`]; protected routes missing an explicit scope fail closed with 403.
/// `Public` is strictly reserved for exact `/api/ping`, and `Exec` routes
/// require an `Authorization: Bearer` token (ambient cookies are rejected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthScope {
    Public,
    Read,
    Operate,
    Maintain,
    Exec,
}
