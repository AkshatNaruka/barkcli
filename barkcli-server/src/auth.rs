//! HTTP auth middleware: token, origin and route scopes (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

// ── Security middleware ──

pub(crate) async fn auth_layer(
    State(state): State<Arc<AppState>>,
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    // Static assets (index.html, js, css) are public — the app carries the
    // token on its own /api requests. Protect only data + websocket routes.
    let path = req.uri().path();
    // `/api/ping` is the one public API route: uptime monitors cannot carry a
    // token, and the payload (time, version, uptime) holds no project data.
    // Exact literal, not a prefix, so it cannot widen to `/api/ping/...`.
    let is_protected =
        path == "/ws" || (path.starts_with("/api/") && path != "/api/ping");
    if !is_protected {
        return Ok(next.run(req).await);
    }

    // Token check (when configured): Authorization: Bearer <token> or ?token=
    if let Some(expected) = &state.token {
        let mut ok = false;
        if let Some(ah) = req.headers().get(header::AUTHORIZATION) {
            if let Ok(s) = ah.to_str() {
                if let Some(bearer) = s.strip_prefix("Bearer ") {
                    ok = const_eq(bearer, expected);
                }
            }
        }
        if !ok {
            if let Some(q) = req.uri().query() {
                for pair in q.split('&') {
                    if let Some((k, v)) = pair.split_once('=') {
                        if k == "token" {
                            let decoded = percent_decode(v);
                            if const_eq(&decoded, expected) {
                                ok = true;
                                break;
                            }
                        }
                    }
                }
            }
        }
        if !ok {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({"error": "unauthorized: missing or invalid token"})),
            )
                .into_response());
        }
    }

    // DNS-rebinding guard: with no token, a page on any domain that resolves
    // to 127.0.0.1 would otherwise pass the same-origin check below (its
    // Origin equals its Host). Without a token, the Host must name this
    // server: a loopback name or the configured (non-wildcard) bind host.
    // Browsers always send Host; an absent one is a non-browser client.
    if state.token.is_none() {
        if let Some(host_hdr) = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()) {
            if !is_allowed_host(host_hdr, &state.host) {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({"error": "request Host does not name this server (set a token to serve other host names)"})),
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

    Ok(next.run(req).await)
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

/// B5.3: coarse route scope classification for centralized authz (design/enforcement
/// increments follow). Not enforced globally yet — see docs/security/AUTHZ_MATRIX.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // wired into middleware enforcement in B5.3+ increments
pub(crate) enum AuthScope {
    Public,
    Read,
    Operate,
    Maintain,
    Exec,
}

#[allow(dead_code)] // wired into middleware enforcement in B5.3+ increments
pub(crate) fn route_scope(method: &str, path: &str) -> AuthScope {
    if path == "/api/ping" {
        return AuthScope::Public;
    }
    if path == "/api/exec" || path == "/api/exec/stream" || path == "/api/open" {
        return AuthScope::Exec;
    }
    if path.starts_with("/api/git/commit")
        || path.starts_with("/api/git/push")
        || path.starts_with("/api/git/merge")
        || path == "/api/git/pr"
        || path.starts_with("/api/git/pr/")
        || path.starts_with("/api/git/assign")
        || path.starts_with("/api/project/init-git")
        || path.starts_with("/api/hooks/install")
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
