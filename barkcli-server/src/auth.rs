//! HTTP auth middleware: token, origin and route scopes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Security middleware ──

pub(crate) async fn auth_layer(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let path = req.uri().path();
    let method = req.method().as_str().to_string();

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

    // Static assets (index.html, js, css) are public — the app carries the
    // token on its own /api requests. Protect only data + websocket routes.
    // `/api/ping` is the one public API route: uptime monitors cannot carry a
    // token, and the payload (time, version, uptime) holds no project data.
    // Exact literal, not a prefix, so it cannot widen to `/api/ping/...`.
    let is_protected =
        path == "/ws" || (path.starts_with("/api/") && path != "/api/ping");
    if !is_protected {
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

    if let Some(expected) = &state.token {
        let mut bearer_ok = false;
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
            .and_then(|raw| session_cookie_value(raw))
            .is_some_and(|value| const_eq(&value, expected));
        if !bearer_ok && !cookie_ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "unauthorized: missing or invalid token"})),
            )
                .into_response());
        }
        // Enforce the route scope registry: the highest-risk exec scope
        // (shell, git push, open) requires the bearer token itself, not just
        // an ambient browser cookie, so a CSRF-style request cannot reach it.
        let scope = route_scope(&method, path);
        if scope == AuthScope::Exec && !bearer_ok {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "exec-scope route requires Authorization: Bearer <token> (cookie sessions cannot run exec actions)"
                })),
            )
                .into_response());
        }
    }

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

    // Route scope classification is enforced above (public exact route and
    // bearer-only exec); unknown public paths are rejected defensively.
    if route_scope(&method, path) == AuthScope::Public {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({"error": "route is not public"})),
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

/// Route scope classification enforced by [`auth_layer`]: the public scope
/// is limited to `/api/ping`, and exec-scope routes require a bearer token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AuthScope {
    Public,
    Read,
    Operate,
    Maintain,
    Exec,
}

pub(crate) fn route_scope(method: &str, path: &str) -> AuthScope {
    if path == "/api/ping" {
        return AuthScope::Public;
    }
    if path == "/api/exec"
        || path == "/api/exec/stream"
        || path == "/api/open"
        || path == "/api/git/commit"
        || path == "/api/git/push"
        || path == "/api/git/merge"
        || path == "/api/git/pr"
        || path == "/api/git/assign"
        || path == "/api/project/init-git"
        || path == "/api/hooks/install"
    {
        return AuthScope::Exec;
    }
    if path.starts_with("/api/repo/") {
        return AuthScope::Read;
    }
    let m = method.to_ascii_uppercase();
    if matches!(m.as_str(), "GET" | "HEAD" | "OPTIONS") {
        return AuthScope::Read;
    }
    if path.contains("/merge") || path.contains("/approve") || path.contains("/request-changes") {
        return AuthScope::Maintain;
    }
    if path.contains("/stop")
        || path.contains("/steer")
        || path.contains("/fork")
        || path.contains("/chat")
        || path.contains("/claim")
        || path.contains("/complete")
        || path.contains("/fail")
    {
        return AuthScope::Operate;
    }
    AuthScope::Maintain
}
