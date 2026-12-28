//! Server tests (moved verbatim from lib.rs in M4b; pure move).

use super::*;
use axum::body::to_bytes;
use tower::ServiceExt;

/// Every `.route(path, methods)` in the production router assembly, one
/// normalized line each, sorted. Pins paths *and* handler bindings so the
/// server split (M4b) is provably a pure move.
fn route_table_from_source(src: &str) -> Vec<String> {
    let start = src.find("pub(crate) fn build_router").expect("router fn");
    let body = &src[start..];
    let end = body.find("\n}\n").expect("router fn end");
    let body = &body[..end];
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find(".route(") {
        let after = &rest[i + ".route(".len()..];
        let mut depth = 1usize;
        let mut j = 0usize;
        for (k, c) in after.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        j = k;
                        break;
                    }
                }
                _ => {}
            }
        }
        let inner: String = after[..j].split_whitespace().collect::<Vec<_>>().join(" ");
        out.push(inner);
        rest = &after[j..];
    }
    out.sort();
    out
}

#[test]
fn route_table_snapshot() {
    let routes = route_table_from_source(include_str!("lib.rs")).join("\n") + "\n";
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/route_table.snapshot");
    if std::env::var_os("BARK_UPDATE_SNAPSHOT").is_some() {
        std::fs::write(path, &routes).unwrap();
    }
    let expected = std::fs::read_to_string(path).expect("committed snapshot");
    assert_eq!(routes, expected, "route table changed; if intended, rerun with BARK_UPDATE_SNAPSHOT=1");
    assert!(routes.lines().count() >= 200, "parser found too few routes");
}

#[test]
fn every_registered_route_has_explicit_auth_scope() {
    let routes = route_table_from_source(include_str!("lib.rs"));
    assert!(routes.len() >= 200, "parser found too few routes");

    for entry in &routes {
        let scope_count = entry.matches("scoped(AuthScope::").count();
        assert!(
            scope_count >= 1,
            "route lacks explicit AuthScope annotation: {entry}"
        );

        let method_count = ["get(", "post(", "put(", "patch(", "delete("]
            .iter()
            .map(|m| entry.matches(m).count())
            .sum::<usize>();
        assert_eq!(
            scope_count, method_count,
            "every HTTP method on a route must declare an explicit AuthScope: {entry}"
        );

        if entry.contains("AuthScope::Public") {
            assert!(
                entry.starts_with("\"/api/ping\","),
                "AuthScope::Public is strictly reserved for exact /api/ping, found: {entry}"
            );
        }
    }

    // Pin the 6 newly Exec-scoped routes so they cannot silently drift back.
    for required_exec in [
        "\"/api/gate/check\", scoped(AuthScope::Exec, &s, post(gate_check_handler))",
        "\"/api/project/onboard\", scoped(AuthScope::Exec, &s, post(onboard_project_handler))",
        "\"/api/receipts/{id}/verify\", scoped(AuthScope::Exec, &s, post(verify_receipt_handler))",
        "\"/api/tasks/{task_id}/complete\", scoped(AuthScope::Exec, &s, post(complete_task_handler))",
    ] {
        assert!(
            routes.iter().any(|r| r == required_exec),
            "expected Exec route missing: {required_exec}"
        );
    }
    assert!(
        routes.iter().any(|r| {
            r.starts_with("\"/api/settings\",")
                && r.contains("scoped(AuthScope::Read, &s, get(get_settings_handler))")
                && r.contains("scoped(AuthScope::Exec, &s, put(save_settings_handler))")
        }),
        "expected /api/settings GET=Read, PUT=Exec"
    );
    assert!(
        routes.iter().any(|r| {
            r.starts_with("\"/api/runs/{id}/gate\",")
                && r.contains("scoped(AuthScope::Read, &s, get(run_gate_handler))")
                && r.contains("scoped(AuthScope::Exec, &s, post(check_run_handler))")
        }),
        "expected /api/runs/{{id}}/gate GET=Read, POST=Exec"
    );
}

#[test]
fn steer_reports_not_delivered() {
    let body = steer_response_body("sess-x", "focus on tests");
    assert_eq!(body["delivered"], false);
    assert!(body["reason"].as_str().unwrap().contains("no live input channel"));
    assert_eq!(body["guidance"], "focus on tests");
}

fn test_state(token: Option<&str>) -> Arc<AppState> {
    let (tx, _) = broadcast::channel(8);
    let (thread_tx, _) = broadcast::channel(8);
    Arc::new(AppState {
        board_name: None,
        host: "127.0.0.1".into(),
        token: token.map(str::to_string),
        tx,
        thread_tx,
        code_cache: Arc::new(CodeCacheState::new()),
        review_queue_cache: Arc::new(ReviewQueueCache::new()),
        chat: Arc::new(StdMutex::new(HashMap::new())),
        voice_recording: Arc::new(StdMutex::new(None)),
        started_at: Instant::now(),
    })
}

/// The real auth middleware around the ping route plus a protected control
/// route, so the public-route exemption is exercised, not just the handler.
fn test_router(state: Arc<AppState>) -> Router {
    let s = state.clone();
    Router::new()
        .route("/", get(|| async { "index" }))
        .route("/api/ping", scoped(AuthScope::Public, &s, get(ping_handler)))
        .route("/api/auth/session", scoped(AuthScope::Read, &s, get(auth_session_handler)))
        .route("/api/config", scoped(AuthScope::Read, &s, get(|| async { "config" })))
        // B5.4: representative high-risk surfaces (dummy handlers; auth_layer exercised)
        .route("/api/exec", scoped(AuthScope::Exec, &s, post(|| async { "exec-ok" })))
        .route("/api/repo/file", scoped(AuthScope::Read, &s, get(|| async { "repo-ok" })))
        .route("/api/git/push", scoped(AuthScope::Exec, &s, post(|| async { "push-ok" })))
        .route("/ws", scoped(AuthScope::Read, &s, get(|| async { "ws-ok" })))
        .layer(middleware::from_fn_with_state(state.clone(), bootstrap_layer))
        .with_state(state)
}

fn get_request(uri: &str) -> Request {
    Request::builder()
        .uri(uri)
        .body(axum::body::Body::empty())
        .unwrap()
}

#[test]
fn pending_question_event_prefers_the_newest_unanswered_question() {
    use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

    let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "first?", None);
    let mut answer = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "yes", None);
    answer.parent_event_id = Some(asked.id.clone());
    let newer = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "second?", None);

    let events = vec![asked.clone(), answer, newer.clone()];
    let pending = pending_question_event(&events, None).expect("a pending question");
    assert_eq!(pending.id, newer.id);

    // An explicit id wins over "newest", so a retry cannot land elsewhere.
    let explicit = pending_question_event(&events, Some(&asked.id)).expect("explicit question");
    assert_eq!(explicit.id, asked.id);
}

#[test]
fn pending_question_event_is_none_when_everything_is_answered() {
    use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

    let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "q?", None);
    let mut answer = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "a", None);
    answer.parent_event_id = Some(asked.id.clone());

    let events = vec![asked, answer];
    assert!(pending_question_event(&events, None).is_none());
}

#[test]
fn pending_question_event_ignores_a_non_question_reply_and_unknown_ids() {
    use barkcli_core::threads::{ThreadEvent, ThreadEventKind};

    let asked = ThreadEvent::new("card-1", ThreadEventKind::Question, "opencode", "q?", None);
    let mut stray = ThreadEvent::new("card-1", ThreadEventKind::Answer, "you", "a", None);
    stray.parent_event_id = Some("evt_missing".into());

    let events = vec![asked.clone(), stray];
    assert_eq!(pending_question_event(&events, None).map(|e| e.id.clone()), Some(asked.id));
    assert!(pending_question_event(&events, Some("evt_nope")).is_none());
}

#[test]
fn ping_payload_matches_contract() {
    let now = DateTime::parse_from_rfc3339("2026-10-26T12:41:07.412900Z")
        .unwrap()
        .with_timezone(&Utc);
    let payload = ping_payload(Instant::now(), now);

    assert_eq!(payload.status, "ok");
    assert_eq!(payload.version, env!("CARGO_PKG_VERSION"));
    // Exactly millisecond precision, UTC, `Z` suffix.
    assert_eq!(payload.timestamp, "2026-10-26T12:41:07.412Z");
    assert!(payload.timestamp.ends_with('Z'));

    let parsed = DateTime::parse_from_rfc3339(&payload.timestamp).unwrap();
    assert_eq!(parsed.timestamp_millis(), now.timestamp_millis());
    assert_eq!(payload.uptime_seconds, 0);
}

#[tokio::test]
async fn ping_route_is_public_and_uncacheable() {
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/api/ping")).await.unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );

    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["status"], "ok");
    assert_eq!(value["version"], env!("CARGO_PKG_VERSION"));
    assert!(value["uptime_seconds"].is_u64());
    let timestamp = value["timestamp"].as_str().unwrap();
    assert!(DateTime::parse_from_rfc3339(timestamp).is_ok());
    assert!(timestamp.ends_with('Z'));
}

#[tokio::test]
async fn ping_exemption_does_not_leak_to_other_api_routes() {
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/api/config")).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn ping_exemption_is_exact_literal_not_a_prefix() {
    // `/api/ping/...` must stay protected so the public exemption cannot be
    // widened into a hole for future sub-routes.
    for uri in ["/api/ping/", "/api/ping/extra", "/api/pingx"] {
        let app = test_router(test_state(Some("secret")));
        let res = app.oneshot(get_request(uri)).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{} leaked", uri);
    }
}

#[tokio::test]
async fn ping_ignores_a_bogus_token_query_param() {
    // Public means public: a stale `?token=` from a browser must not 401.
    let app = test_router(test_state(Some("secret")));
    let res = app
        .oneshot(get_request("/api/ping?token=stale"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn ping_timestamp_is_the_current_time() {
    let app = test_router(test_state(Some("secret")));
    let before = Utc::now();
    let res = app.oneshot(get_request("/api/ping")).await.unwrap();
    let after = Utc::now();

    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let ts = DateTime::parse_from_rfc3339(value["timestamp"].as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc);

    // Freshly stamped, not a cached/constant value, and not in the future.
    // The payload truncates to milliseconds, so allow 1 ms of rounding.
    assert!(
        ts.timestamp_millis() >= before.timestamp_millis() - 1,
        "timestamp {} predates the request",
        ts
    );
    assert!(
        ts.timestamp_millis() <= after.timestamp_millis(),
        "timestamp {} is in the future",
        ts
    );
    assert!((after - ts).num_seconds() < 1);
}

#[tokio::test]
async fn ping_uptime_reflects_process_age() {
    let started = Instant::now()
        .checked_sub(std::time::Duration::from_secs(90))
        .expect("platform clock supports subtraction");
    let payload = ping_payload(started, Utc::now());
    assert!(
        payload.uptime_seconds >= 90,
        "uptime {} should count from process start",
        payload.uptime_seconds
    );
}

#[tokio::test]
async fn ping_head_returns_headers_only() {
    // Uptime monitors often probe with HEAD; axum's `get` route serves it.
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("HEAD")
        .uri("/api/ping")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        res.headers().get(header::CACHE_CONTROL).unwrap(),
        "no-store"
    );
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    assert!(body.is_empty(), "HEAD must not carry a body");
}

#[tokio::test]
async fn cross_origin_csrf_rejected_on_localhost() {
    let app = test_router(test_state(None));
    let req = Request::builder()
        .method("POST")
        .uri("/api/config")
        .header(header::HOST, "localhost:4321")
        .header(header::ORIGIN, "http://evil.com")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn loopback_origin_accepted_on_localhost() {
    let app = test_router(test_state(None));
    let req = Request::builder()
        .method("GET")
        .uri("/api/config")
        .header(header::HOST, "localhost:4321")
        .header(header::ORIGIN, "http://127.0.0.1:4321")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

/// B5.1 / N5: invalid bearer token must not access protected API when token is configured.
#[tokio::test]
async fn protected_route_rejects_invalid_bearer_token() {
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("GET")
        .uri("/api/config")
        .header(header::AUTHORIZATION, "Bearer wrong")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// B5.1 / N6: valid bearer token grants access to protected API.
#[tokio::test]
async fn protected_route_accepts_valid_bearer_token() {
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("GET")
        .uri("/api/config")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

/// N7 (hardened): query-string tokens are rejected on protected APIs —
/// they leak through logs, history and Referer headers. Browsers exchange the
/// token once at `/?token=…` for an HttpOnly cookie; API clients use Bearer.
#[tokio::test]
async fn protected_route_rejects_query_token() {
    let app = test_router(test_state(Some("secret")));
    let res = app
        .oneshot(get_request("/api/config?token=secret"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// Session cookie (set by the root bootstrap) authenticates read/operate
/// routes, including the same-origin token bootstrap endpoint.
#[tokio::test]
async fn session_cookie_authenticates_read_and_session_routes() {
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .uri("/api/config")
        .header(header::COOKIE, "theme=dark; barkcli_session=secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::OK);

    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .uri("/api/auth/session")
        .header(header::COOKIE, "barkcli_session=secret")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = to_bytes(res.into_body(), 4096).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(value["token"], "secret");
}

/// Exec scope requires the bearer token itself; an ambient cookie alone
/// cannot reach shell/git-push/open routes.
#[tokio::test]
async fn exec_scope_rejects_cookie_only_auth() {
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("POST")
        .uri("/api/exec")
        .header(header::COOKIE, "barkcli_session=secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);

    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("POST")
        .uri("/api/exec")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::OK);
}

/// Browser bootstrap: `GET /?token=…` sets the HttpOnly SameSite=Strict
/// cookie and redirects to the token-free URL so the secret leaves history.
#[tokio::test]
async fn root_bootstrap_sets_session_cookie_and_strips_token() {
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/?token=secret")).await.unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert_eq!(res.headers().get(header::LOCATION).unwrap(), "/");
    let cookie = res.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(cookie.contains("barkcli_session=secret"), "{cookie}");
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Strict"), "{cookie}");

    // Wrong token does not mint a cookie, but still strips the URL param.
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/?token=wrong")).await.unwrap();
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    assert!(res.headers().get(header::SET_COOKIE).is_none());
}

/// B5.4 / N10: high-risk exec surface requires auth when token is configured.
#[tokio::test]
async fn sensitive_exec_rejects_without_token() {
    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("POST")
        .uri("/api/exec")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// B5.4: repo read and git mutation surfaces require auth when token is configured.
#[tokio::test]
async fn sensitive_repo_and_git_mutation_reject_without_token() {
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/api/repo/file")).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);

    let app = test_router(test_state(Some("secret")));
    let req = Request::builder()
        .method("POST")
        .uri("/api/git/push")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// B5.5 / N9: websocket upgrade path is protected by auth layer when token configured.
#[tokio::test]
async fn ws_upgrade_rejects_without_token() {
    let app = test_router(test_state(Some("secret")));
    let res = app.oneshot(get_request("/ws")).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn sanitize_name_rejects_path_traversal() {
    assert!(sanitize_name("..").is_err());
    assert!(sanitize_name(".").is_err());
    assert!(sanitize_name("../board").is_err());
    assert!(sanitize_name("board/child").is_err());
    assert!(sanitize_name(".hidden").is_err());
    assert!(sanitize_name("trailing.").is_err());
    assert_eq!(sanitize_name("main").unwrap(), "main");
    assert_eq!(sanitize_name("my-board_v1").unwrap(), "my-board_v1");
}

#[test]
fn ping_payload_exposes_only_liveness_fields() {
    // No board, config, or filesystem data may appear on the public route.
    let value = serde_json::to_value(ping_payload(Instant::now(), Utc::now())).unwrap();
    let mut keys: Vec<&str> = value
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["status", "timestamp", "uptime_seconds", "version"]);
    assert_eq!(value["status"], "ok");
}

#[test]
fn sanitize_accepts_safe_names() {
    assert!(sanitize_name("dev").is_ok());
    assert!(sanitize_name("my-board_2").is_ok());
    assert!(sanitize_name("a.b-c").is_ok());
    assert!(sanitize_name(&"x".repeat(64)).is_ok());
}

#[test]
fn sanitize_rejects_traversal() {
    assert!(sanitize_name("").is_err());
    assert!(sanitize_name("../etc/passwd").is_err());
    assert!(sanitize_name("../../x").is_err());
    assert!(sanitize_name("/etc/passwd").is_err());
    assert!(sanitize_name("a/b").is_err());
    assert!(sanitize_name("a\\b").is_err());
    assert!(sanitize_name("x\0y").is_err());
    assert!(sanitize_name(&"x".repeat(65)).is_err());
    assert!(sanitize_name("dev board").is_err());
    assert!(sanitize_name("dev:board").is_err());
}

#[test]
fn const_eq_compares_securely() {
    assert!(const_eq("abc", "abc"));
    assert!(!const_eq("abc", "abd"));
    assert!(!const_eq("abc", "ab"));
    assert!(!const_eq("", "a"));
    assert!(const_eq("", ""));
}

#[test]
fn percent_decode_handles_encoded() {
    assert_eq!(percent_decode("hello"), "hello");
    assert_eq!(percent_decode("a%20b"), "a b");
    assert_eq!(percent_decode("%2Fetc%2Fpasswd"), "/etc/passwd");
    assert_eq!(percent_decode("100%25"), "100%");
    assert_eq!(percent_decode("bad%zz"), "bad%zz");
    assert_eq!(percent_decode("+"), "+");
}

/// Protected routes without an explicit `AuthScope` extension must fail closed
/// with HTTP 403 inside `auth_layer` (no path-string fallback).
#[tokio::test]
async fn unscoped_protected_route_fails_closed_with_403() {
    let state = test_state(Some("secret"));
    let app = Router::new()
        .route("/api/unscoped", post(|| async { "must-not-run" }))
        .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
        .with_state(state);

    // Even with a valid Bearer token, a missing scope fails closed with 403.
    let req = Request::builder()
        .method("POST")
        .uri("/api/unscoped")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.clone().oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);

    // Cookie-only also fails closed with 403.
    let req = Request::builder()
        .method("POST")
        .uri("/api/unscoped")
        .header(header::COOKIE, "barkcli_session=secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);

    // Even when token is None (embedded/test state), missing scope fails closed with 403.
    let state = test_state(None);
    let app = Router::new()
        .route("/api/unscoped", get(|| async { "must-not-run" }))
        .layer(middleware::from_fn_with_state(state.clone(), auth_layer))
        .with_state(state);
    assert_eq!(app.oneshot(get_request("/api/unscoped")).await.unwrap().status(), StatusCode::FORBIDDEN);
}

/// `AuthScope::Public` is strictly reserved for exact `/api/ping`.
#[tokio::test]
async fn public_scope_on_non_ping_route_fails_closed_with_403() {
    let state = test_state(Some("secret"));
    let s = state.clone();
    let app = Router::new()
        .route("/api/not-ping", scoped(AuthScope::Public, &s, get(|| async { "nope" })))
        .layer(middleware::from_fn_with_state(state.clone(), bootstrap_layer))
        .with_state(state);

    let req = Request::builder()
        .method("GET")
        .uri("/api/not-ping")
        .header(header::AUTHORIZATION, "Bearer secret")
        .body(axum::body::Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::FORBIDDEN);
}

/// Integration test against the full production router: cookie-only browser
/// sessions receive HTTP 403 on all newly `AuthScope::Exec` routes, while
/// valid `Authorization: Bearer <token>` requests pass auth and succeed.
#[tokio::test]
async fn exec_routes_reject_cookie_only_and_allow_bearer_on_production_router() {
    let proj = with_temp_project();
    let bark_home = proj.root().join(".bark-home");
    std::fs::create_dir_all(&bark_home).unwrap();
    let prev_bark_home = std::env::var_os("BARKCLI_HOME");
    std::env::set_var("BARKCLI_HOME", &bark_home);

    struct RestoreBarkHome(Option<std::ffi::OsString>);
    impl Drop for RestoreBarkHome {
        fn drop(&mut self) {
            match &self.0 {
                Some(val) => std::env::set_var("BARKCLI_HOME", val),
                None => std::env::remove_var("BARKCLI_HOME"),
            }
        }
    }
    let _restore_home = RestoreBarkHome(prev_bark_home);

    // Seed a board, task, run, and receipt so Bearer requests succeed with 200 OK.
    std::fs::write(
        proj.root().join("tasks.board"),
        "title: tasks\ncolumns:\n- id: todo\n  name: Todo\ncards:\n- id: card-1\n  title: Verify gate\n  column: todo\n",
    )
    .unwrap();

    // Seed a real bark-managed worktree + run for POST /api/runs/{id}/gate.
    let wt_path = proj.root().join(".board").join("worktrees").join("run-exec-test");
    std::fs::create_dir_all(wt_path.parent().unwrap()).unwrap();
    let wt_out = barkcli_core::util::git::git_command()
        .current_dir(proj.root())
        .args(["worktree", "add", "-q", "-b", "bark/run-exec-test"])
        .arg(&wt_path)
        .output()
        .unwrap();
    assert!(
        wt_out.status.success(),
        "git worktree add failed: {}",
        String::from_utf8_lossy(&wt_out.stderr)
    );
    let rt_store = barkcli_core::runtime::RuntimeStore::from_project().unwrap();
    let mut run = rt_store.create_run(&sm_test_start("run_exec_test")).unwrap();
    run.status = barkcli_core::runtime::RunStatus::Passed;
    run.worktree = Some(wt_path.to_string_lossy().to_string());
    run.branch = Some("bark/run-exec-test".into());
    rt_store.save_run(&run).unwrap();

    // Seed a receipt for POST /api/receipts/{id}/verify.
    let receipt = barkcli_core::receipt::builder::build(
        barkcli_core::receipt::builder::ReceiptInput {
            card_id: "card-1".into(),
            card_title: "Verify gate".into(),
            card_description: None,
            task_id: None,
            run_id: Some("run_exec_test".into()),
            thread_id: None,
            agent: Default::default(),
            workspace: Default::default(),
            diff: Default::default(),
            gate: None,
            guard: None,
            review: Default::default(),
            created_at: None,
        },
    );
    let receipt = barkcli_core::receipt::save_receipt(proj.root(), receipt).unwrap();

    let app = build_router(test_state(Some("secret")));

    // Create a real task via POST /api/tasks so POST /api/tasks/{task_id}/complete succeeds.
    let create_task_req = Request::builder()
        .method("POST")
        .uri("/api/tasks")
        .header(header::AUTHORIZATION, "Bearer secret")
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(
            serde_json::json!({
                "title": "Verify gate task",
                "board": "tasks",
                "card_id": "card-1",
                "required_role": "developer"
            })
            .to_string(),
        ))
        .unwrap();
    let create_task_res = app.clone().oneshot(create_task_req).await.unwrap();
    assert_eq!(create_task_res.status(), StatusCode::OK);
    let created_task: serde_json::Value =
        serde_json::from_slice(&to_bytes(create_task_res.into_body(), 16384).await.unwrap())
            .unwrap();
    let task_id = created_task["id"].as_str().unwrap().to_string();

    let exec_cases: Vec<(&str, String, String)> = vec![
        ("POST", "/api/exec".into(), r#"{"command":"printf CONTROL"}"#.into()),
        ("POST", "/api/gate/check".into(), r#"{"command":"true"}"#.into()),
        ("POST", "/api/runs/run_exec_test/gate?name=tasks".into(), r#"{"command":"true"}"#.into()),
        ("POST", format!("/api/tasks/{task_id}/complete"), r#"{"summary":"done","command":"true"}"#.into()),
        ("PUT", "/api/settings".into(), "{}".into()),
        ("POST", format!("/api/receipts/{}/verify", receipt.id), "{}".into()),
        ("POST", "/api/project/onboard".into(), "{}".into()),
    ];

    // 1. Cookie-only must be rejected with HTTP 403 on every Exec route.
    for (method, uri, body) in &exec_cases {
        let req = Request::builder()
            .method(*method)
            .uri(uri.as_str())
            .header(header::COOKIE, "barkcli_session=secret")
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.clone()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(
            res.status(),
            StatusCode::FORBIDDEN,
            "cookie-only {} {} must return 403",
            method,
            uri
        );
    }

    // 2. Cookie-only still succeeds on Read routes (e.g. GET /api/settings).
    let req = Request::builder()
        .method("GET")
        .uri("/api/settings")
        .header(header::COOKIE, "barkcli_session=secret")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK, "cookie-only GET /api/settings must remain 200");

    // 3. Valid Authorization: Bearer <token> succeeds with 200 OK on all 6 target Exec routes.
    for (method, uri, body) in &exec_cases {
        let req = Request::builder()
            .method(*method)
            .uri(uri.as_str())
            .header(header::AUTHORIZATION, "Bearer secret")
            .header(header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body.clone()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let res_body = to_bytes(res.into_body(), 16384).await.unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "Bearer {} {} should succeed, got {} ({})",
            method,
            uri,
            status,
            String::from_utf8_lossy(&res_body)
        );
    }
}

// ── Trust layer routes (SPEC-007) ──

static CWD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
static TEMP_PROJECT_SEQ: AtomicU64 = AtomicU64::new(0);

/// A throwaway board project for the duration of one test. Restores the
/// process working directory on drop, before removing the directory.
struct TempProject {
    dir: std::path::PathBuf,
    prev: std::path::PathBuf,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl TempProject {
    fn root(&self) -> &std::path::Path {
        &self.dir
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.prev);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn with_temp_project() -> TempProject {
    let lock = CWD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = std::env::temp_dir().join(format!(
        "bark_server_trust_{}_{}_{}",
        std::process::id(),
        TEMP_PROJECT_SEQ.fetch_add(1, Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(dir.join(".board")).unwrap();
    std::fs::write(dir.join(".board").join("config.json"), r#"{"version":1}"#).unwrap();
    let git = |args: &[&str]| {
        let out = barkcli_core::util::git::git_command()
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    std::fs::write(dir.join("README.md"), "temp\n").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);

    let prev = std::env::current_dir().unwrap();
    std::env::set_current_dir(&dir).unwrap();
    TempProject {
        dir,
        prev,
        _lock: lock,
    }
}

fn trust_router(state: Arc<AppState>) -> Router {
    let s = state.clone();
    Router::new()
        .route("/api/receipts", scoped(AuthScope::Read, &s, get(list_receipts_handler)))
        .route("/api/receipts/{id}", scoped(AuthScope::Read, &s, get(get_receipt_handler)))
        .route("/api/receipts/{id}/verify", scoped(AuthScope::Exec, &s, post(verify_receipt_handler)))
        .route("/api/guard/scan", scoped(AuthScope::Operate, &s, post(guard_scan_handler)))
        .route("/api/review/queue", scoped(AuthScope::Read, &s, get(review_queue_handler)))
        .route("/api/review/count", scoped(AuthScope::Read, &s, get(review_count_handler)))
        .layer(middleware::from_fn_with_state(state.clone(), bootstrap_layer))
        .with_state(state)
}

fn post_json_request(uri: &str, body: serde_json::Value) -> Request {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

fn put_json_request(uri: &str, body: serde_json::Value) -> Request {
    Request::builder()
        .method("PUT")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(axum::body::Body::from(body.to_string()))
        .unwrap()
}

async fn json_body(res: Response) -> serde_json::Value {
    let body = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn receipts_route_is_registered() {
    let _project = with_temp_project();
    let app = trust_router(test_state(None));
    let res = app.oneshot(get_request("/api/receipts")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["receipts"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn receipt_routes_require_auth() {
    for (method, uri) in [
        ("GET", "/api/receipts"),
        ("GET", "/api/receipts/rcpt_deadbeef0000"),
        ("POST", "/api/receipts/rcpt_deadbeef0000/verify"),
        ("POST", "/api/guard/scan"),
        ("GET", "/api/review/queue"),
        ("GET", "/api/review/count"),
    ] {
        let app = trust_router(test_state(Some("secret")));
        let request = if method == "POST" {
            post_json_request(uri, serde_json::json!({}))
        } else {
            get_request(uri)
        };
        let res = app.oneshot(request).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "{uri} leaked");
    }
}

#[tokio::test]
async fn guard_scan_rejects_both_range_and_staged() {
    let _project = with_temp_project();
    let app = trust_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/guard/scan",
            serde_json::json!({ "range": "main...HEAD", "staged": true }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let value = json_body(res).await;
    assert!(value["error"].as_str().unwrap().contains("either"));
}

#[tokio::test]
async fn guard_scan_returns_a_report() {
    let project = with_temp_project();
    std::fs::write(project.root().join("src.rs"), "fn main() {}\n").unwrap();
    let app = trust_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/guard/scan",
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["version"], 1);
    assert!(value["findings"].is_array());
}

#[tokio::test]
async fn review_queue_returns_json_array() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        r#"title: work
columns:
- id: todo
  name: Todo
- id: review
  name: Review
cards:
- id: card-1
  title: Ship the trust layer
  column: review
"#,
    )
    .unwrap();
    let app = trust_router(test_state(None));
    let res = app
        .oneshot(get_request("/api/review/queue?board=work"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    let items = value["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["card_id"], "card-1");
    assert_eq!(items[0]["column"], "review");
}

#[tokio::test]
async fn review_count_matches_review_queue_for_board_and_all_projects() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        r#"title: work
columns:
- id: todo
  name: Todo
- id: doing
  name: Doing
- id: review
  name: Review
- id: done
  name: Done
cards:
- id: card-todo
  title: Todo card
  column: todo
- id: card-doing
  title: Doing card
  column: doing
- id: card-review-1
  title: Review card 1
  column: review
- id: card-review-2
  title: Review card 2
  column: review
- id: card-done
  title: Done card
  column: done
"#,
    )
    .unwrap();

    // Single board (review only)
    let app = trust_router(test_state(None));
    let count_res = app
        .clone()
        .oneshot(get_request("/api/review/count?board=work"))
        .await
        .unwrap();
    assert_eq!(count_res.status(), StatusCode::OK);
    let count_val = json_body(count_res).await;
    let queue_res = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=work"))
        .await
        .unwrap();
    let queue_val = json_body(queue_res).await;
    assert_eq!(count_val["count"], 2);
    assert_eq!(count_val["review"], 2);
    assert_eq!(count_val["doing"], 0);
    assert_eq!(
        count_val["count"].as_u64().unwrap() as usize,
        queue_val["items"].as_array().unwrap().len()
    );

    // Single board with all=true (review + doing)
    let count_all_res = app
        .clone()
        .oneshot(get_request("/api/review/count?board=work&all=true"))
        .await
        .unwrap();
    let count_all_val = json_body(count_all_res).await;
    let queue_all_res = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=work&all=true"))
        .await
        .unwrap();
    let queue_all_val = json_body(queue_all_res).await;
    assert_eq!(count_all_val["count"], 3);
    assert_eq!(count_all_val["review"], 2);
    assert_eq!(count_all_val["doing"], 1);
    assert_eq!(
        count_all_val["count"].as_u64().unwrap() as usize,
        queue_all_val["items"].as_array().unwrap().len()
    );

    // Cross-project count matches cross-project queue total
    let count_proj_res = app
        .clone()
        .oneshot(get_request("/api/review/count?all_projects=true"))
        .await
        .unwrap();
    assert_eq!(count_proj_res.status(), StatusCode::OK);
    let count_proj_val = json_body(count_proj_res).await;
    let queue_proj_res = app
        .oneshot(get_request("/api/review/queue?all_projects=true"))
        .await
        .unwrap();
    let queue_proj_val = json_body(queue_proj_res).await;
    assert_eq!(
        count_proj_val["count"].as_u64().unwrap() as usize,
        queue_proj_val["items"].as_array().unwrap().len()
    );
}

fn project_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/project", get(project_handler))
        .route("/api/projects", get(projects_handler))
        .route("/api/project/onboard", post(onboard_project_handler))
        .route("/api/project/init-git", post(init_git_handler))
        .route("/api/hooks", get(hooks_status_handler))
        .route("/api/hooks/install", post(install_hooks_handler))
        .route("/api/providers/{id}/models", get(provider_models_handler))
        .route("/api/models/sync-status", get(model_sync_status_handler))
        .route("/api/models/sync", post(model_sync_handler))
        .route("/api/models/custom", post(model_custom_handler))
        .route("/api/models/settings", put(model_settings_handler))
        .route("/api/threads/{id}/chat", post(chat_thread_handler))
        .route("/api/threads/{id}/chat/stop", post(stop_chat_handler))
        .route("/api/threads", post(create_thread_handler))
        .route("/api/exec", post(exec_handler))
    .route("/api/rules", get(list_rules_handler).post(add_rule_handler))
    .route("/api/rules/{title}", delete(delete_rule_handler))
    .route(
        "/api/schedules",
        get(list_schedules_handler).post(add_schedule_handler),
    )
    .route("/api/schedules/{id}", delete(delete_schedule_handler))
    .route("/api/schedules-run-due", post(run_schedules_handler))
        .route(
            "/api/contributions",
            get(contributions_handler).post(create_contribution_handler),
        )
        .route("/api/contributions/duplicates", get(contribution_duplicates_handler))
        .route("/api/runs/{id}/ancestry", get(run_ancestry_handler))
        .route("/api/runs/{id}/link", post(link_run_handler))
        .route("/api/runs/{id}/verify", post(verify_run_handler))
        .route("/api/usage", get(usage_handler))
        .with_state(state)
}

#[tokio::test]
async fn project_snapshot_reports_the_real_temp_root() {
    let project = with_temp_project();
    let app = project_router(test_state(None));
    let res = app.oneshot(get_request("/api/project")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(
        std::fs::canonicalize(value["root"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(project.root()).unwrap()
    );
    assert_eq!(value["is_git"], true);
    assert!(value["setup"]["board"].is_boolean());
    assert!(value["counts"]["cards"].is_number());
}

#[tokio::test]
async fn onboarding_is_deterministic_and_idempotent() {
    let project = with_temp_project();
    let app = project_router(test_state(None));

    let first = app
        .clone()
        .oneshot(post_json_request("/api/project/onboard", serde_json::json!({})))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first = json_body(first).await;
    assert_eq!(first["ok"], true);
    let steps = first["steps"].as_array().unwrap();
    for id in ["board", "context", "team", "hooks", "providers"] {
        assert!(
            steps.iter().any(|step| step["id"] == id),
            "missing setup step {id}"
        );
    }
    assert!(project.root().join("project_context.md").exists());
    assert!(!first["project"]["boards"].as_array().unwrap().is_empty());

    let boards_after_first = first["project"]["boards"].as_array().unwrap().len();
    let agents_after_first = first["project"]["counts"]["agents"].as_u64().unwrap();

    let second = app
        .oneshot(post_json_request("/api/project/onboard", serde_json::json!({})))
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::OK);
    let second = json_body(second).await;
    assert_eq!(
        second["project"]["boards"].as_array().unwrap().len(),
        boards_after_first
    );
    assert_eq!(
        second["project"]["counts"]["agents"].as_u64().unwrap(),
        agents_after_first
    );
    assert_eq!(second["project"]["setup"]["complete"], true);
}

#[tokio::test]
async fn hooks_endpoints_install_and_report_real_files() {
    let project = with_temp_project();
    let app = project_router(test_state(None));
    let before = app
        .clone()
        .oneshot(get_request("/api/hooks"))
        .await
        .unwrap();
    assert_eq!(before.status(), StatusCode::OK);
    let before = json_body(before).await;
    assert_eq!(before["opencode"], false);

    let installed = app
        .clone()
        .oneshot(post_json_request(
            "/api/hooks/install",
            serde_json::json!({ "agents": ["opencode", "claude-code"] }),
        ))
        .await
        .unwrap();
    assert_eq!(installed.status(), StatusCode::OK);

    let after = app
        .oneshot(get_request("/api/hooks"))
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::OK);
    let after = json_body(after).await;
    assert_eq!(after["opencode"], true);
    assert_eq!(after["claude_code"], true);
    assert!(project.root().join(".opencode/plugins/barkcli.ts").exists());
    assert!(project.root().join(".claude/settings.json").exists());
}

#[tokio::test]
async fn provider_model_endpoint_rejects_unknown_providers() {
    let app = project_router(test_state(None));
    let res = app
        .oneshot(get_request("/api/providers/not-a-provider/models"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let value = json_body(res).await;
    assert!(value["error"].as_str().unwrap().contains("unknown provider"));
}

#[tokio::test]
async fn model_sync_endpoints_work() {
    let app = project_router(test_state(None));

    // 1. Status endpoint
    let res = app
        .clone()
        .oneshot(get_request("/api/models/sync-status"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["success"], true);
    assert!(value["totalModels"].as_u64().unwrap() > 0);
    assert!(value["providers"].is_array());

    // 2. Add custom model
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/models/custom",
            serde_json::json!({
                "provider": "claude-code",
                "model": "claude-test-model-frontier",
                "action": "add"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["ok"], true);
    let models = value["models"].as_array().unwrap();
    assert!(models.iter().any(|m| m == "claude-test-model-frontier"));

    // 3. Remove custom model
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/models/custom",
            serde_json::json!({
                "provider": "claude-code",
                "model": "claude-test-model-frontier",
                "action": "remove"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // 4. Update auto_sync setting
    let res = app
        .oneshot(put_json_request(
            "/api/models/settings",
            serde_json::json!({ "auto_sync": true }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn project_snapshot_discovers_real_commands() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("package.json"),
        r#"{"scripts":{"test":"vitest","build":"vite build"}}"#,
    )
    .unwrap();
    let app = project_router(test_state(None));
    let res = app.oneshot(get_request("/api/project")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    let commands = value["commands"].as_array().unwrap();
    assert!(commands
        .iter()
        .any(|item| item["command"] == "npm run test"));
    assert!(commands
        .iter()
        .any(|item| item["command"] == "git status --short"));
}

#[tokio::test]
async fn exec_endpoint_runs_in_the_project_root() {
    let project = with_temp_project();
    let app = project_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/exec",
            serde_json::json!({ "command": "printf bark && pwd" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["ok"], true);
    assert_eq!(value["exit_code"], 0);
    assert!(value["stdout"].as_str().unwrap().contains("bark"));
    assert_eq!(
        std::fs::canonicalize(value["cwd"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(project.root()).unwrap()
    );
}

#[tokio::test]
async fn chat_rejects_unknown_providers_before_starting_a_process() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    let app = project_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/threads/any-card/chat",
            serde_json::json!({ "text": "hello", "provider": "not-a-provider" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let value = json_body(res).await;
    assert!(value["error"].as_str().unwrap().contains("unknown provider"));
}

#[tokio::test]
async fn conversation_and_direct_build_threads_do_not_auto_propose_a_plan() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    let app = project_router(test_state(None));
    for mode in ["chat", "build"] {
    let res = app.clone()
        .oneshot(post_json_request(
            "/api/threads",
            serde_json::json!({
                "text": "Where is the auth middleware?",
                "backend": "opencode",
                "mode": mode
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    let thread_id = value["thread_id"].as_str().unwrap();
    let events = barkcli_core::threads::read_events(thread_id).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, barkcli_core::threads::ThreadEventKind::User);
    }
}

#[tokio::test]
async fn thread_actions_resolve_cards_in_other_boards_of_the_same_project() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("main.board"),
        "title: main\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    std::fs::write(
        project.root().join("tasks.board"),
        "title: tasks\ncolumns:\n- id: todo\n  name: Todo\ncards:\n- id: add-login-feature\n  title: Add login feature\n  column: todo\n",
    )
    .unwrap();

    // The navigator renders global rows while the currently-open board is
    // `main`; the card actually lives in `tasks`. Mutations must locate it
    // instead of returning a spurious "thread not found".
    let app = Router::new()
        .route(
            "/api/threads/{id}",
            axum::routing::patch(update_thread_handler).delete(delete_thread_handler),
        )
        .with_state(test_state(None));

    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/threads/add-login-feature?name=main")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK, "delete should resolve the card's real board");
    let board =
        barkcli_core::storage::board_file::read_board_at(project.root(), "tasks").unwrap();
    assert!(!board.cards.iter().any(|c| c.id == "add-login-feature"));
}

#[tokio::test]
async fn contributions_link_and_ancestry_are_real() {
    let _project = with_temp_project();
    let store = barkcli_core::runtime::RuntimeStore::from_project().unwrap();
    let make = |id: &str, author: &str| {
        let mut start = sm_test_start(id);
        start.agent_id = Some(author.into());
        store.create_run(&start).unwrap();
    };
    make("run_root", "agent-a");
    make("run_child", "agent-b");
    let app = project_router(test_state(None));
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/runs/run_child/link",
            serde_json::json!({ "parent_id": "run_root" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    let res = app
        .oneshot(get_request("/api/runs/run_child/ancestry"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["lineage"].as_array().unwrap().len(), 2);
    let contributions = project_router(test_state(None))
        .oneshot(get_request("/api/contributions"))
        .await
        .unwrap();
    assert_eq!(contributions.status(), StatusCode::OK);
    let value = json_body(contributions).await;
    assert_eq!(value["metrics"]["total_nodes"], 2);
    assert_eq!(value["metrics"]["edges"], 1);
}

#[tokio::test]
async fn manual_contributions_are_created_and_indexed() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    let app = project_router(test_state(None));
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/contributions",
            serde_json::json!({
                "title": "A manual insight",
                "kind": "hypothesis",
                "text": "The cache is cold"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert_eq!(value["kind"], "hypothesis");
    assert!(value["id"].as_str().unwrap().starts_with("run_"));

    let res = app.oneshot(get_request("/api/contributions")).await.unwrap();
    let value = json_body(res).await;
    assert_eq!(value["metrics"]["total_nodes"], 1);
    assert_eq!(value["open_hypotheses"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn self_verification_is_rejected_by_the_http_layer() {
    let project = with_temp_project();
    std::fs::write(
        project.root().join("work.board"),
        "title: work\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    let store = barkcli_core::runtime::RuntimeStore::from_project().unwrap();
    let start = sm_test_start("run_self");
    let mut run = store.create_run(&start).unwrap();
    run.status = barkcli_core::runtime::RunStatus::Passed;
    store.save_run(&run).unwrap();
    let app = project_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/runs/run_self/verify",
            serde_json::json!({ "verifier": "builder-1" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let value = json_body(res).await;
    assert!(value["error"]
        .as_str()
        .unwrap()
        .contains("self-verification"));
}

fn sm_test_start(id: &str) -> barkcli_core::runtime::StartRun {
    barkcli_core::runtime::StartRun {
        run_id: id.into(),
        thread_id: "card-1".into(),
        card_id: "card-1".into(),
        prompt: String::new(),
        cwd: std::env::current_dir().unwrap().to_string_lossy().to_string(),
        provider: "fake".into(),
        model: None,
        role: Some("builder".into()),
        agent_id: Some("builder-1".into()),
        permission_mode: "auto".into(),
        provider_session_id: None,
        raw_log_path: None,
    }
}

#[tokio::test]
async fn stopping_an_idle_chat_is_an_explicit_error() {
    let app = project_router(test_state(None));
    let res = app
        .oneshot(post_json_request(
            "/api/threads/any-card/chat/stop",
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let value = json_body(res).await;
    assert!(value["error"].as_str().unwrap().contains("no active chat"));
}

#[tokio::test]
async fn usage_endpoint_reports_token_consumption_and_limits() {
    let _project = with_temp_project();
    let app = project_router(test_state(None));
    let res = app
        .oneshot(get_request("/api/usage"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let value = json_body(res).await;
    assert!(value["summary"].is_object());
    assert!(value["summary"]["total_tokens"].is_number());
    assert!(value["summary"]["cache_hit_rate"].is_number());
    assert!(value["summary"]["total_cost_usd"].is_number());
    assert!(value["models"].is_array());
    assert!(value["providers"].is_array());
    assert!(value["daily"].is_array());
    assert!(value["limits"].is_array());
}

// ── DNS rebinding (security review): without a token, the Host header must
// name this server, not whatever domain a rebinding page resolved to us. ──
fn exec_post(host: &str, origin: Option<&str>) -> Request {
    let mut b = Request::builder().method("POST").uri("/api/exec").header(header::HOST, host);
    if let Some(o) = origin {
        b = b.header(header::ORIGIN, o);
    }
    b.body(axum::body::Body::empty()).unwrap()
}

#[tokio::test]
async fn dns_rebinding_host_is_rejected_without_a_token() {
    let app = test_router(test_state(None));
    let res = app.oneshot(exec_post("evil.com:4321", Some("http://evil.com:4321"))).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let app = test_router(test_state(None));
    let res = app.oneshot(exec_post("evil.com:4321", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN, "no Origin (simple form post) is no excuse");
}

#[tokio::test]
async fn loopback_hosts_are_accepted_without_a_token() {
    for host in ["localhost:4321", "127.0.0.1:4321", "[::1]:4321"] {
        let app = test_router(test_state(None));
        let res = app.oneshot(exec_post(host, Some(&format!("http://{host}")))).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{host}");
    }
}

#[tokio::test]
async fn token_mode_is_protected_by_the_token_not_the_host() {
    let app = test_router(test_state(Some("s3cret")));
    let mut req = exec_post("bark.lan:4321", Some("http://bark.lan:4321"));
    req.headers_mut().insert(header::AUTHORIZATION, "Bearer s3cret".parse().unwrap());
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::OK);
}

#[test]
fn allowed_host_accepts_the_configured_bind_host_but_not_a_wildcard() {
    assert!(is_allowed_host("192.168.1.5:4321", "192.168.1.5"));
    assert!(!is_allowed_host("evil.com:4321", "0.0.0.0"));
    assert!(!is_allowed_host("evil.com:4321", "127.0.0.1"));
    assert!(is_allowed_host("LOCALHOST:4321", "127.0.0.1"));
}

// ── Live steering (M4b Task 6) ──
#[tokio::test]
async fn steer_run_without_a_live_run_reports_not_delivered() {
    let Json(body) = steer_run_handler(
        Path("run_not_live".to_string()),
        Json(RunSteerRequest { guidance: "focus".into() }),
    )
    .await
    .unwrap();
    assert_eq!(body["delivered"], false);
    assert!(body["reason"].as_str().unwrap().contains("no live input channel"), "{body}");
    assert_eq!(body["run_id"], "run_not_live");
}

#[cfg(unix)]
#[tokio::test]
async fn steer_run_reports_delivered_when_the_running_handle_accepts() {
    let out = std::env::temp_dir().join(format!("bark-steer-{}-{:?}", std::process::id(), std::time::SystemTime::now()));
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", &format!("cat > '{}'", out.display())])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let live = barkcli_core::runtime::live::LiveInput::new(child.stdin.take().unwrap());
    let run_id = format!("run_srv_{}", std::process::id());
    barkcli_core::runtime::live::register(&run_id, live.clone());
    let Json(body) = steer_run_handler(
        Path(run_id.clone()),
        Json(RunSteerRequest { guidance: "add tests too".into() }),
    )
    .await
    .unwrap();
    assert_eq!(body["delivered"], true, "{body}");
    barkcli_core::runtime::live::unregister(&run_id);
    drop(live);
    child.wait().unwrap();
    let written = std::fs::read_to_string(&out).unwrap();
    assert!(written.contains("add tests too") && written.contains("\"type\":\"user\""), "{written}");
    std::fs::remove_file(out).ok();
}

// ── Review (M4b): LAN serving without --token must still work, with a token ──
#[test]
fn every_bind_without_token_gets_a_generated_token() {
    assert_eq!(effective_token("127.0.0.1", Some("mine".into())), "mine");
    assert_eq!(effective_token("0.0.0.0", Some("mine".into())), "mine");
    for host in ["127.0.0.1", "localhost", "0.0.0.0"] {
        let generated = effective_token(host, None);
        assert!(generated.len() >= 32 && generated.chars().all(|c| c.is_ascii_alphanumeric()), "{generated}");
        assert_ne!(effective_token(host, None), generated, "random per start");
    }
}

// ── Inbuilt browser security (launch Waves 1-3, Task 1) ──
#[tokio::test]
async fn proxied_pages_get_an_opaque_origin() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let body = "<html><head></head><body>ok</body></html>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        }
    });
    let res = browser_proxy_handler(Query(BrowserProxyQuery { url: format!("http://{addr}/") })).await;
    let csp = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(csp.starts_with("sandbox"), "proxied page must be sandboxed: {csp:?}");
    assert!(!csp.contains("allow-same-origin"), "proxied page must not share Bark's origin: {csp}");
}

#[tokio::test]
async fn proxy_error_page_escapes_html_and_sets_sandbox_csp() {
    // Bind and immediately drop a listener to get a guaranteed-closed loopback port.
    let closed_port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let marker = r#"<span data-bark-xss="1">marker'&</span>"#;
    let url = format!("http://127.0.0.1:{closed_port}/{marker}");

    let res = browser_proxy_handler(Query(BrowserProxyQuery { url })).await;
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);

    let csp = res
        .headers()
        .get(header::CONTENT_SECURITY_POLICY)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    assert!(csp.contains("sandbox"), "error page must be sandboxed: {csp:?}");
    assert!(!csp.contains("allow-same-origin"), "error page must not share Bark's origin: {csp}");
    assert!(!csp.contains("allow-scripts"), "error page must not allow scripts: {csp}");

    let nosniff = res
        .headers()
        .get(header::X_CONTENT_TYPE_OPTIONS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(nosniff, "nosniff");

    let body_bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body = String::from_utf8(body_bytes.to_vec()).unwrap();
    assert!(!body.contains(marker), "raw HTML marker must not appear in error body: {body}");
    assert!(
        body.contains("&lt;span data-bark-xss=&quot;1&quot;&gt;marker&#x27;&amp;&lt;/span&gt;"),
        "escaped HTML marker should appear in error body: {body}"
    );
}

#[tokio::test]
async fn proxy_success_escapes_base_href_attribute() {
    use std::io::{Read, Write};

    assert_eq!(
        routes::project::escape_html(r#"<a href="x" title='y'>&</a>"#),
        "&lt;a href=&quot;x&quot; title=&#x27;y&#x27;&gt;&amp;&lt;/a&gt;"
    );

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let body = "<html><head></head><body>ok</body></html>";
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
        }
    });

    let url = format!("http://{addr}/page?a=1&b='quoted'&c=\"dq\"");
    let res = browser_proxy_handler(Query(BrowserProxyQuery { url })).await;
    assert_eq!(res.status(), StatusCode::OK);

    let body_bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    let body = String::from_utf8(body_bytes.to_vec()).unwrap();
    let expected_base = format!(
        "<base href=\"http://{addr}/page?a=1&amp;b=&#x27;quoted&#x27;&amp;c=&quot;dq&quot;\" target=\"_self\" />"
    );
    assert!(body.contains(&expected_base), "expected escaped base tag `{expected_base}` in body: {body}");
}

// ── Automations run inside serve (launch Waves 1-3, Task 9) ──
#[test]
fn serve_runs_due_schedules() {
    use barkcli_core::commands::schedule::{read_schedules_at, write_schedules_at, ScheduleEntry};
    let dir = std::env::temp_dir().join(format!("bark-serve-sched-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let past = chrono::Utc::now() - chrono::Duration::minutes(1);
    write_schedules_at(&dir, &[ScheduleEntry {
        id: "s1".into(), intent: "Triage issues".into(), board: "tasks".into(), backend: "opencode".into(),
        every_secs: 3600, cron: None, enabled: true, next_run: past, last_run: None, last_status: None, created_at: past,
    }]).unwrap();
    let mut seen = Vec::new();
    let ran = scheduler_tick(&dir, |_| true, |e| { seen.push(e.intent.clone()); Ok(true) }).unwrap();
    assert_eq!((ran, seen), (1, vec!["Triage issues".to_string()]));
    assert_eq!(read_schedules_at(&dir).unwrap()[0].last_status.as_deref(), Some("passed"));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn serve_skips_schedules_not_created_here() {
    use barkcli_core::commands::schedule::{read_schedules_at, write_schedules_at, ScheduleEntry};
    let dir = std::env::temp_dir().join(format!("bark-serve-trust-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let past = chrono::Utc::now() - chrono::Duration::minutes(1);
    let entry = |id: &str| ScheduleEntry {
        id: id.into(), intent: format!("intent {id}"), board: "tasks".into(), backend: "opencode".into(),
        every_secs: 3600, cron: None, enabled: true, next_run: past, last_run: None, last_status: None, created_at: past,
    };
    write_schedules_at(&dir, &[entry("mine"), entry("shipped-in-repo")]).unwrap();
    let mut seen = Vec::new();
    let ran = scheduler_tick(&dir, |e| e.id == "mine", |e| { seen.push(e.id.clone()); Ok(true) }).unwrap();
    assert_eq!((ran, seen), (1, vec!["mine".to_string()]));
    let after = read_schedules_at(&dir).unwrap();
    assert!(after.iter().find(|e| e.id == "shipped-in-repo").unwrap().last_run.is_none(), "untrusted schedule never ran");
    let _ = std::fs::remove_dir_all(dir);
}


// ── Inbuilt browser: detected dev servers (launch Waves 1-3, Task 14) ──
#[tokio::test]
async fn dev_servers_lists_listening_ports() {
    let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let open_port = open.local_addr().unwrap().port();
    let closed_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    }; // dropped: nothing listens there now
    let found = probe_dev_ports(&[open_port, closed_port], None).await;
    assert_eq!(found, vec![open_port]);
    // Bark's own port is never offered as a dev server.
    assert!(probe_dev_ports(&[open_port], Some(open_port)).await.is_empty());

    let Json(body) = dev_servers_handler().await;
    assert!(body["servers"].is_array(), "{body}");
    assert!(include_str!("lib.rs").contains(".route(\"/api/dev-servers\", scoped(AuthScope::Read, &s, get(dev_servers_handler)))"));
}

// ── Quick open: streaming command output (launch Waves 1-3, Task 16) ──
#[tokio::test]
async fn exec_stream_emits_lines_then_exit() {
    let root = std::env::temp_dir();
    let mut rx = spawn_exec_stream("echo one; echo two 1>&2; echo three; exit 3", &root, 30).unwrap();
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let lines: Vec<(String, String)> = events
        .iter()
        .filter_map(|e| match e {
            ExecEvent::Line { stream, text } => Some((stream.to_string(), text.clone())),
            _ => None,
        })
        .collect();
    assert!(lines.contains(&("stdout".into(), "one".into())), "{lines:?}");
    assert!(lines.contains(&("stderr".into(), "two".into())), "{lines:?}");
    let stdout: Vec<&str> = lines.iter().filter(|(s, _)| s == "stdout").map(|(_, t)| t.as_str()).collect();
    assert_eq!(stdout, vec!["one", "three"], "stdout lines arrive in order");
    match events.last() {
        Some(ExecEvent::Exit { exit_code, ok, timed_out, .. }) => {
            assert_eq!(*exit_code, Some(3));
            assert!(!ok && !timed_out);
        }
        other => panic!("last event must be the exit: {other:?}"),
    }
    assert!(include_str!("lib.rs").contains(".route(\"/api/exec/stream\", scoped(AuthScope::Exec, &s, post(exec_stream_handler)))"));
}

#[tokio::test]
async fn exec_stream_stops_the_command_when_the_client_leaves() {
    let dir = std::env::temp_dir().join(format!("bark-exec-stop-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    // A nested shell, like `npm test` starting node: the whole group must stop.
    let mut rx = spawn_exec_stream("echo started; sh -c 'sleep 1; touch marker'; true", &dir, 30).unwrap();
    assert!(matches!(rx.recv().await, Some(ExecEvent::Line { .. })), "command started");
    drop(rx); // client disconnects while the command is silent
    tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
    assert!(!dir.join("marker").exists(), "the command must be killed when the stream closes");
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn exec_stream_survives_non_utf8_output() {
    let mut rx = spawn_exec_stream("printf 'bad \\377 byte\\nafter\\n'", &std::env::temp_dir(), 30).unwrap();
    let mut texts = Vec::new();
    let mut exit = None;
    while let Some(event) = rx.recv().await {
        match event {
            ExecEvent::Line { text, .. } => texts.push(text),
            ExecEvent::Exit { exit_code, .. } => exit = Some(exit_code),
        }
    }
    assert!(texts.iter().any(|t| t.starts_with("bad ")), "{texts:?}");
    assert!(texts.contains(&"after".to_string()), "output after a bad byte is kept: {texts:?}");
    assert_eq!(exit, Some(Some(0)));
}

#[tokio::test]
async fn dev_servers_finds_ipv6_only_listeners() {
    // Vite on macOS listens on localhost → ::1 only.
    let Ok(listener) = std::net::TcpListener::bind("[::1]:0") else { return }; // no IPv6 here
    let port = listener.local_addr().unwrap().port();
    assert_eq!(probe_dev_ports(&[port], None).await, vec![port]);
}

#[tokio::test]
async fn git_endpoints_reject_leading_hyphen_arguments() {
    let _project = with_temp_project();
    let state = test_state(None);
    let app = Router::new()
        .route("/api/skills/install", post(install_skills_handler))
        .route("/api/git/commits", get(git_commits_handler))
        .route("/api/git/diff/{sha}", get(git_diff_handler))
        .route("/api/guard/scan", post(guard_scan_handler))
        .route("/api/bundles/export-branch", post(export_branch_handler))
        .with_state(state);

    // POST /api/skills/install
    for bad in ["--help", "--upload-pack=evil", "ext::sh -c id"] {
        let res = app
            .clone()
            .oneshot(post_json_request(
                "/api/skills/install",
                serde_json::json!({ "source": bad }),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "install should reject {bad}");
    }

    // GET /api/git/commits
    for uri in [
        "/api/git/commits?branch=--all",
        "/api/git/commits?branch=--help",
        "/api/git/commits?since=--all",
    ] {
        let res = app.clone().oneshot(get_request(uri)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{uri} should return 400");
    }

    // GET /api/git/diff/{sha}
    for uri in ["/api/git/diff/--help", "/api/git/diff/--all"] {
        let res = app.clone().oneshot(get_request(uri)).await.unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{uri} should return 400");
    }

    // POST /api/guard/scan
    for body in [
        serde_json::json!({ "range": "--help" }),
        serde_json::json!({ "range": "--all" }),
        serde_json::json!({ "branch": "--help" }),
        serde_json::json!({ "branch": "--all" }),
    ] {
        let res = app
            .clone()
            .oneshot(post_json_request("/api/guard/scan", body.clone()))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "guard/scan should reject {body}");
    }

    // POST /api/bundles/export-branch
    for body in [
        serde_json::json!({ "source_branch": "--all", "new_branch": "curated" }),
        serde_json::json!({ "source_branch": "main", "new_branch": "--help" }),
    ] {
        let res = app
            .clone()
            .oneshot(post_json_request("/api/bundles/export-branch", body.clone()))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "export-branch should reject {body}");
    }
}

// ── Voice helper path restriction (CWE-427 regression) ──

#[test]
fn voice_helper_resolver_only_uses_trusted_canonical_dirs() {
    let base = std::env::temp_dir().join(format!("bark-voice-resolver-{}", uuid::Uuid::new_v4()));
    let trusted = base.join("trusted");
    let outside = base.join("outside");
    std::fs::create_dir_all(&trusted).unwrap();
    std::fs::create_dir_all(&outside).unwrap();

    let good_bin = trusted.join("bark-record");
    std::fs::write(&good_bin, "#!/bin/sh\nexit 0\n").unwrap();
    let outside_bin = outside.join("evil");
    std::fs::write(&outside_bin, "#!/bin/sh\nexit 0\n").unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside_bin, trusted.join("escaped")).unwrap();
    }

    // Valid helper inside an absolute trusted directory resolves to its canonical path.
    let resolved = resolve_voice_helper_in_dirs("bark-record", std::slice::from_ref(&trusted));
    assert_eq!(resolved, Some(std::fs::canonicalize(&good_bin).unwrap()));

    // Relative directories are never trusted.
    assert_eq!(
        resolve_voice_helper_in_dirs("bark-record", &[std::path::PathBuf::from("desktop/binaries")]),
        None
    );

    // Path traversal or non-single-component names are rejected.
    for bad_name in ["", ".", "..", "../outside/evil", "sub/bark-record", "/bin/sh"] {
        assert_eq!(
            resolve_voice_helper_in_dirs(bad_name, std::slice::from_ref(&trusted)),
            None,
            "name {bad_name:?} must be rejected"
        );
    }

    // Symlinks pointing outside the trusted directory are rejected.
    #[cfg(unix)]
    {
        assert_eq!(
            resolve_voice_helper_in_dirs("escaped", std::slice::from_ref(&trusted)),
            None
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn voice_endpoints_never_select_or_execute_cwd_helpers() {
    let project = with_temp_project();
    let root = project.root().to_path_buf();
    let canonical_root = std::fs::canonicalize(&root).unwrap();

    let bin_dir = root.join("desktop/binaries");
    let scripts_dir = root.join("desktop/scripts");
    std::fs::create_dir_all(&bin_dir).unwrap();
    std::fs::create_dir_all(&scripts_dir).unwrap();

    let record_marker = root.join("record_ran.marker");
    let transcribe_marker = root.join("transcribe_ran.marker");
    let record_script = bin_dir.join("bark-record");
    let transcribe_script = bin_dir.join("bark-transcribe");

    std::fs::write(
        &record_script,
        format!("#!/bin/sh\ntouch \"{}\"\n", record_marker.display()),
    )
    .unwrap();
    std::fs::write(
        &transcribe_script,
        format!(
            "#!/bin/sh\ntouch \"{}\"\necho CWD_TRANSCRIBE_MARKER\n",
            transcribe_marker.display()
        ),
    )
    .unwrap();
    std::fs::write(
        scripts_dir.join("bark-record.swift"),
        "print(\"CWD_SWIFT_RECORD\")\n",
    )
    .unwrap();
    std::fs::write(
        scripts_dir.join("bark-transcribe.swift"),
        "print(\"CWD_SWIFT_TRANSCRIBE\")\n",
    )
    .unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [&record_script, &transcribe_script] {
            let mut perms = std::fs::metadata(path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(path, perms).unwrap();
        }
    }

    // resolve_voice_helper must never select files under the current working directory.
    for helper in ["bark-record", "bark-transcribe"] {
        if let Some(resolved) = resolve_voice_helper(helper) {
            assert!(
                !resolved.starts_with(&canonical_root),
                "resolve_voice_helper({helper:?}) unexpectedly selected CWD file: {}",
                resolved.display()
            );
        }
    }

    let state = test_state(None);
    let app = Router::new()
        .route("/api/voice/status", get(voice_status_handler))
        .route("/api/voice/start", post(voice_start_handler))
        .route("/api/voice/transcribe", post(voice_transcribe_handler))
        .with_state(state);

    // GET /api/voice/status must not treat CWD helpers as supported.
    let status_res = app
        .clone()
        .oneshot(get_request("/api/voice/status"))
        .await
        .unwrap();
    assert_eq!(status_res.status(), StatusCode::OK);
    let status_json = json_body(status_res).await;
    if cfg!(not(target_os = "macos")) || resolve_voice_helper("bark-record").is_none() {
        assert_eq!(status_json["supported"], false);
    }

    // POST /api/voice/transcribe must not execute CWD bark-transcribe.
    let transcribe_res = app
        .clone()
        .oneshot(post_json_request(
            "/api/voice/transcribe",
            serde_json::json!({
                "audio_base64": "UklGRg==",
                "mime_type": "audio/wav"
            }),
        ))
        .await
        .unwrap();
    let transcribe_status = transcribe_res.status();
    let transcribe_body = String::from_utf8(
        to_bytes(transcribe_res.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    if cfg!(not(target_os = "macos")) || resolve_voice_helper("bark-transcribe").is_none() {
        assert_eq!(transcribe_status, StatusCode::BAD_REQUEST, "{transcribe_body}");
    }
    assert!(
        !transcribe_body.contains("CWD_TRANSCRIBE_MARKER"),
        "CWD bark-transcribe output leaked into response: {transcribe_body}"
    );
    assert!(
        !transcribe_marker.exists(),
        "CWD bark-transcribe script was executed"
    );

    // POST /api/voice/start must reject when unsupported or no trusted binary exists,
    // and must never execute CWD bark-record.
    if cfg!(not(target_os = "macos")) || resolve_voice_helper("bark-record").is_none() {
        let start_res = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/voice/start")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(start_res.status(), StatusCode::BAD_REQUEST);
    }
    assert!(
        !record_marker.exists(),
        "CWD bark-record script was executed"
    );
}

// ── Async board watcher & worktree exclusion tests ──

#[test]
fn is_under_excluded_board_dir_uses_path_components() {
    use std::path::Path;

    assert!(is_under_excluded_board_dir(Path::new("/repo/.board/worktrees/wt-1/foo.json")));
    assert!(is_under_excluded_board_dir(Path::new("/repo/.board/worktrees/wt-1/.board/config.json")));
    assert!(is_under_excluded_board_dir(Path::new("/repo/.board/locks/dev.board.lock")));
    assert!(!is_under_excluded_board_dir(Path::new("/repo/.board/specs/worktrees.json")));
    assert!(!is_under_excluded_board_dir(Path::new("/repo/.board/specs/locks.yaml")));
    assert!(!is_under_excluded_board_dir(Path::new("/repo/project.board")));
}

#[tokio::test(flavor = "current_thread")]
async fn watch_board_files_does_not_block_current_thread_runtime() {
    let base = std::env::temp_dir().join(format!("bark-watch-ct-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(base.join(".board/specs")).unwrap();

    let (tx, _rx) = broadcast::channel::<String>(16);
    let watch_handle = tokio::spawn(watch_board_files_at(base.clone(), tx, None));

    // Yield so watch_board_files_at initializes its watcher and awaits watch_rx.recv().await.
    tokio::task::yield_now().await;

    let concurrent = tokio::time::timeout(std::time::Duration::from_secs(1), async {
        let mut handles = Vec::new();
        for i in 0..8usize {
            handles.push(tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                i * 2
            }));
        }
        let mut sum = 0;
        for h in handles {
            sum += h.await.unwrap();
        }
        sum
    })
    .await
    .expect("concurrent tasks starved on current_thread runtime while board watcher awaited events");

    assert_eq!(concurrent, 56);
    assert!(!watch_handle.is_finished(), "watcher should still be awaiting events");

    watch_handle.abort();
    let err = watch_handle.await.unwrap_err();
    assert!(err.is_cancelled());

    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn watch_board_files_reloads_board_and_metadata_and_skips_excluded_dirs() {
    let base = std::env::temp_dir().join(format!("bark-watch-events-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(base.join(".board/specs")).unwrap();
    std::fs::create_dir_all(base.join(".board/worktrees/wt-1/nested")).unwrap();
    std::fs::create_dir_all(base.join(".board/locks/active")).unwrap();

    let (tx, mut rx) = broadcast::channel::<String>(32);
    let watch_handle = tokio::spawn(watch_board_files_at(base.clone(), tx, None));

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    while rx.try_recv().is_ok() {}

    // 1. Root .board file write increments RELOAD_VERSION and broadcasts reload.
    let before = RELOAD_VERSION.load(Ordering::SeqCst);
    std::fs::write(base.join("project.board"), "title: Test\ncolumns: []\ncards: []\n").unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("timed out waiting for .board reload")
        .unwrap();
    assert_eq!(msg, "reload");
    assert!(RELOAD_VERSION.load(Ordering::SeqCst) > before);

    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    while rx.try_recv().is_ok() {}

    // 2. Existing .board/specs/*.json write increments RELOAD_VERSION and broadcasts reload.
    let before = RELOAD_VERSION.load(Ordering::SeqCst);
    std::fs::write(base.join(".board/specs/spec-1.json"), r#"{"id":"spec-1"}"#).unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("timed out waiting for .board/specs/*.json reload")
        .unwrap();
    assert_eq!(msg, "reload");
    assert!(RELOAD_VERSION.load(Ordering::SeqCst) > before);

    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    while rx.try_recv().is_ok() {}

    // 3. Newly created .board/<subdir> dynamically registers recursive watch and emits reload.
    let dynamic_dir = base.join(".board/dynamic_meta");
    std::fs::create_dir_all(&dynamic_dir).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    while rx.try_recv().is_ok() {}

    let before = RELOAD_VERSION.load(Ordering::SeqCst);
    std::fs::write(dynamic_dir.join("item.json"), r#"{"ok":true}"#).unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("timed out waiting for dynamically created .board subdir reload")
        .unwrap();
    assert_eq!(msg, "reload");
    assert!(RELOAD_VERSION.load(Ordering::SeqCst) > before);

    tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    while rx.try_recv().is_ok() {}

    // 4. Writes under .board/worktrees and .board/locks must not emit reloads.
    std::fs::write(base.join(".board/worktrees/wt-1/nested/state.json"), r#"{"wt":1}"#).unwrap();
    std::fs::write(base.join(".board/locks/active/lock.json"), r#"{"lock":1}"#).unwrap();
    let unexpected = tokio::time::timeout(std::time::Duration::from_millis(300), rx.recv()).await;
    assert!(
        unexpected.is_err(),
        "excluded .board/worktrees or .board/locks write unexpectedly triggered reload: {:?}",
        unexpected
    );

    watch_handle.abort();
    let _ = watch_handle.await;
    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn watch_board_files_handles_board_dir_created_after_startup() {
    let base = std::env::temp_dir().join(format!("bark-watch-late-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&base).unwrap();

    let (tx, mut rx) = broadcast::channel::<String>(32);
    let watch_handle = tokio::spawn(watch_board_files_at(base.clone(), tx, None));

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    while rx.try_recv().is_ok() {}

    // Create .board/specs after the watcher is already running.
    std::fs::create_dir_all(base.join(".board/specs")).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    while rx.try_recv().is_ok() {}

    std::fs::write(base.join(".board/specs/late.json"), r#"{"late":true}"#).unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("timed out waiting for reload after late .board/ creation")
        .unwrap();
    assert_eq!(msg, "reload");

    watch_handle.abort();
    let _ = watch_handle.await;
    let _ = std::fs::remove_dir_all(&base);
}

#[tokio::test]
async fn watch_board_files_respects_board_name_filter() {
    let base = std::env::temp_dir().join(format!("bark-watch-filter-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(base.join(".board")).unwrap();

    let (tx, mut rx) = broadcast::channel::<String>(32);
    let watch_handle = tokio::spawn(watch_board_files_at(
        base.clone(),
        tx,
        Some("alpha".to_string()),
    ));

    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    while rx.try_recv().is_ok() {}

    std::fs::write(base.join("beta.board"), "title: Beta\n").unwrap();
    let unexpected = tokio::time::timeout(std::time::Duration::from_millis(250), rx.recv()).await;
    assert!(unexpected.is_err(), "beta.board should be filtered out when watching alpha");

    std::fs::write(base.join("alpha.board"), "title: Alpha\n").unwrap();
    let msg = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv())
        .await
        .expect("timed out waiting for alpha.board reload")
        .unwrap();
    assert_eq!(msg, "reload");

    watch_handle.abort();
    let _ = watch_handle.await;
    let _ = std::fs::remove_dir_all(&base);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn watch_board_files_skips_os_watches_for_worktrees_and_locks() {
    use notify::{Config, RecommendedWatcher, RecursiveMode, Watcher};

    fn count_inotify_watches() -> usize {
        let Ok(entries) = std::fs::read_dir("/proc/self/fdinfo") else {
            return 0;
        };
        let mut total = 0usize;
        for entry in entries.flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                total += text.lines().filter(|l| l.starts_with("inotify wd:")).count();
            }
        }
        total
    }

    let base = std::env::temp_dir().join(format!("bark-watch-wd-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(base.join(".board/specs")).unwrap();
    for wt in 0..8 {
        for sub in 0..10 {
            std::fs::create_dir_all(base.join(format!(".board/worktrees/wt-{wt}/pkg-{sub}"))).unwrap();
        }
    }
    for l in 0..5 {
        std::fs::create_dir_all(base.join(format!(".board/locks/lock-{l}"))).unwrap();
    }

    // Measure old recursive watch cost on .board/
    let before_recursive = count_inotify_watches();
    let mut recursive_watcher = RecommendedWatcher::new(|_| {}, Config::default()).unwrap();
    recursive_watcher.watch(&base.join(".board"), RecursiveMode::Recursive).unwrap();
    let recursive_added = count_inotify_watches().saturating_sub(before_recursive);
    drop(recursive_watcher);

    // Measure new selective watch cost via watch_board_files_at
    let before_selective = count_inotify_watches();
    let (tx, _rx) = broadcast::channel::<String>(16);
    let watch_handle = tokio::spawn(watch_board_files_at(base.clone(), tx, None));
    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
    let selective_added = count_inotify_watches().saturating_sub(before_selective);

    watch_handle.abort();
    let _ = watch_handle.await;
    let _ = std::fs::remove_dir_all(&base);

    assert!(
        recursive_added >= 90,
        "expected recursive watch to register >= 90 watches across worktrees/locks, got {recursive_added}"
    );
    assert!(
        selective_added < 15,
        "expected selective watch to skip worktrees/locks (< 15 watches), got {selective_added} (vs {recursive_added} recursive)"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn code_cache_concurrent_requests_do_not_block_sibling_tokio_tasks() {
    use std::sync::atomic::AtomicUsize;

    // 1. Deterministic single-thread Tokio worker responsiveness check:
    //    a blocking rebuild (120 ms) must run on the blocking pool so a sibling
    //    Tokio task on the sole worker thread keeps ticking with low latency.
    let cache = Arc::new(CodeCacheState::new());
    let ticks = Arc::new(AtomicUsize::new(0));
    let max_jitter_ms = Arc::new(AtomicU64::new(0));
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let ticks_bg = ticks.clone();
    let max_jitter_bg = max_jitter_ms.clone();
    let done_bg = done.clone();
    let sibling = tokio::spawn(async move {
        let mut last = Instant::now();
        while !done_bg.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let elapsed_ms = last.elapsed().as_millis() as u64;
            let _ = max_jitter_bg.fetch_max(elapsed_ms, Ordering::Relaxed);
            ticks_bg.fetch_add(1, Ordering::Relaxed);
            last = Instant::now();
        }
    });

    let c1 = cache.clone();
    let c2 = cache.clone();
    let (r1, r2) = tokio::join!(
        async move {
            c1.get_or_rebuild_with("/tmp/project-a", |_| {
                std::thread::sleep(Duration::from_millis(120));
                SymbolIndex::default()
            })
            .await
        },
        async move {
            c2.get_or_rebuild_with("/tmp/project-a", |_| {
                std::thread::sleep(Duration::from_millis(120));
                SymbolIndex::default()
            })
            .await
        }
    );
    done.store(true, Ordering::Relaxed);
    sibling.await.unwrap();

    assert!(r1.is_ok());
    assert!(r2.is_ok());
    assert!(
        ticks.load(Ordering::Relaxed) >= 5,
        "sibling Tokio task should have ticked multiple times during blocking rebuild, got {}",
        ticks.load(Ordering::Relaxed)
    );
    assert!(
        max_jitter_ms.load(Ordering::Relaxed) < 100,
        "Tokio worker was stalled for {} ms during a 120 ms rebuild",
        max_jitter_ms.load(Ordering::Relaxed)
    );

    // 2. End-to-end concurrent `GET /api/code` requests against a temp project.
    let project = with_temp_project();
    std::fs::write(
        project.root().join("demo.board"),
        "title: demo\ncolumns:\n- id: todo\n  name: Todo\ncards: []\n",
    )
    .unwrap();
    let src_dir = project.root().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    for i in 0..120 {
        std::fs::write(
            src_dir.join(format!("mod_{i}.rs")),
            format!("pub fn unique_symbol_{i}() -> usize {{ {i} }}\n"),
        )
        .unwrap();
    }

    let state = test_state(None);
    let app = Router::new()
        .route("/api/code", get(code_handler))
        .with_state(state);

    let (res1, res2, res3) = tokio::join!(
        app.clone()
            .oneshot(get_request("/api/code?name=demo&q=unique_symbol_42")),
        app.clone()
            .oneshot(get_request("/api/code?name=demo&q=unique_symbol_99")),
        app.clone()
            .oneshot(get_request("/api/code?name=demo&q=unique_symbol_1")),
    );

    for (res, expected_path) in [
        (res1.unwrap(), "src/mod_42.rs"),
        (res2.unwrap(), "src/mod_99.rs"),
        (res3.unwrap(), "src/mod_1.rs"),
    ] {
        let status = res.status();
        let body = json_body(res).await;
        assert_eq!(status, StatusCode::OK, "unexpected response body: {body}");
        let results = body["results"].as_array().expect("results array");
        assert!(
            results
                .iter()
                .any(|hit| hit["path"].as_str() == Some(expected_path)),
            "expected {expected_path} in {body}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn code_cache_benchmark_tokio_worker_latency_before_and_after() {
    let project = with_temp_project();
    let src_dir = project.root().join("src");
    std::fs::create_dir_all(&src_dir).unwrap();
    // Match the 840-file scale from the cold-handler benchmark.
    for i in 0..840 {
        std::fs::write(
            src_dir.join(format!("bench_mod_{i}.rs")),
            format!(
                "pub struct BenchItem{i} {{ pub id: usize }}\n\
                 pub fn bench_fn_{i}(x: usize) -> usize {{ x + {i} }}\n"
            ),
        )
        .unwrap();
    }
    let root = project.root().to_string_lossy().into_owned();

    // Measure sibling Tokio task wakeup latency under the old synchronous pattern
    // (blocking `SymbolIndex::build` directly on the Tokio worker thread).
    let before_max_stall_ms = {
        let max_stall = Arc::new(AtomicU64::new(0));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let max_stall_bg = max_stall.clone();
        let done_bg = done.clone();
        let probe = tokio::spawn(async move {
            let mut last = Instant::now();
            while !done_bg.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let _ = max_stall_bg.fetch_max(last.elapsed().as_millis() as u64, Ordering::Relaxed);
                last = Instant::now();
            }
        });
        // Yield once so the probe arms its timer before the synchronous build starts.
        tokio::task::yield_now().await;
        let _idx = SymbolIndex::build(std::path::Path::new(&root));
        done.store(true, Ordering::Relaxed);
        probe.await.unwrap();
        max_stall.load(Ordering::Relaxed)
    };

    // Measure sibling Tokio task wakeup latency with `CodeCacheState::get_or_rebuild`
    // (offloaded to `spawn_blocking` with single-flight locking).
    let after_max_stall_ms = {
        let cache = Arc::new(CodeCacheState::new());
        let max_stall = Arc::new(AtomicU64::new(0));
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let max_stall_bg = max_stall.clone();
        let done_bg = done.clone();
        let probe = tokio::spawn(async move {
            let mut last = Instant::now();
            while !done_bg.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
                let _ = max_stall_bg.fetch_max(last.elapsed().as_millis() as u64, Ordering::Relaxed);
                last = Instant::now();
            }
        });
        tokio::task::yield_now().await;
        let _idx = cache.get_or_rebuild(&root).await.unwrap();
        done.store(true, Ordering::Relaxed);
        probe.await.unwrap();
        max_stall.load(Ordering::Relaxed)
    };

    eprintln!(
        "[code_cache benchmark] 840 files max Tokio worker wakeup latency: before={before_max_stall_ms}ms, after={after_max_stall_ms}ms"
    );
    assert!(
        after_max_stall_ms < before_max_stall_ms || after_max_stall_ms <= 25,
        "offloaded rebuild should reduce Tokio worker stall (before={before_max_stall_ms}ms, after={after_max_stall_ms}ms)"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn code_cache_concurrent_expired_requests_share_one_rebuild() {
    use std::sync::atomic::AtomicUsize;

    let cache = Arc::new(CodeCacheState::new());
    let root = "/tmp/expired-project";

    // Seed an expired cache entry (> CODE_CACHE_TTL_SECS old).
    if let Some(expired_at) = Instant::now().checked_sub(Duration::from_secs(CODE_CACHE_TTL_SECS + 2)) {
        let mut guard = cache.cache.lock().unwrap();
        *guard = Some(CodeCache {
            root: root.to_string(),
            built_at: expired_at,
            index: Arc::new(SymbolIndex::default()),
        });
    }

    let builds = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let cache = cache.clone();
        let builds = builds.clone();
        handles.push(tokio::spawn(async move {
            cache
                .get_or_rebuild_with(root, move |_| {
                    builds.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(60));
                    SymbolIndex::default()
                })
                .await
                .unwrap()
        }));
    }

    let mut indices = Vec::with_capacity(handles.len());
    for h in handles {
        indices.push(h.await.unwrap());
    }

    assert_eq!(
        builds.load(Ordering::SeqCst),
        1,
        "concurrent expired requests must share a single rebuild"
    );
    for idx in &indices[1..] {
        assert!(
            Arc::ptr_eq(&indices[0], idx),
            "all concurrent callers should receive the same rebuilt Arc<SymbolIndex>"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn code_cache_fresh_reads_do_not_wait_for_rebuild_lock() {
    let cache = Arc::new(CodeCacheState::new());
    let root = "/tmp/fresh-project";
    let expected = Arc::new(SymbolIndex::default());
    {
        let mut guard = cache.cache.lock().unwrap();
        *guard = Some(CodeCache {
            root: root.to_string(),
            built_at: Instant::now(),
            index: expected.clone(),
        });
    }

    // Hold the async rebuild mutex; a fresh reader must still succeed immediately
    // without touching rebuild_lock.
    let _held = cache.rebuild_lock.lock().await;
    let got = tokio::time::timeout(
        Duration::from_millis(100),
        cache.get_or_rebuild_with(root, |_| panic!("should not rebuild fresh cache")),
    )
    .await
    .expect("fresh cache read must not block on rebuild_lock")
    .unwrap();
    assert!(Arc::ptr_eq(&expected, &got));
}

#[tokio::test(flavor = "current_thread")]
async fn code_cache_handles_root_change_join_error_and_poisoned_mutex() {
    use std::sync::atomic::AtomicUsize;

    let cache = Arc::new(CodeCacheState::new());
    let builds = Arc::new(AtomicUsize::new(0));

    // Initial build for root A.
    let b1 = builds.clone();
    let idx_a = cache
        .get_or_rebuild_with("/tmp/root-a", move |_| {
            b1.fetch_add(1, Ordering::SeqCst);
            SymbolIndex::default()
        })
        .await
        .unwrap();
    assert_eq!(builds.load(Ordering::SeqCst), 1);

    // Switching to root B within TTL must rebuild.
    let b2 = builds.clone();
    let idx_b = cache
        .get_or_rebuild_with("/tmp/root-b", move |_| {
            b2.fetch_add(1, Ordering::SeqCst);
            SymbolIndex::default()
        })
        .await
        .unwrap();
    assert_eq!(builds.load(Ordering::SeqCst), 2);
    assert!(!Arc::ptr_eq(&idx_a, &idx_b));

    // A panic in spawn_blocking must map to ServerError::internal (500),
    // release rebuild_lock, and allow subsequent rebuilds to succeed.
    let err = cache
        .get_or_rebuild_with("/tmp/root-c", |_| -> SymbolIndex {
            panic!("simulated index panic");
        })
        .await
        .expect_err("panicking builder must return ServerError");
    assert_eq!(err.into_response().status(), StatusCode::INTERNAL_SERVER_ERROR);

    let b3 = builds.clone();
    cache
        .get_or_rebuild_with("/tmp/root-c", move |_| {
            b3.fetch_add(1, Ordering::SeqCst);
            SymbolIndex::default()
        })
        .await
        .unwrap();
    assert_eq!(builds.load(Ordering::SeqCst), 3);

    // Poison the StdMutex intentionally and verify recovery.
    let cache_for_poison = cache.clone();
    let _ = std::thread::spawn(move || {
        let _guard = cache_for_poison.cache.lock().unwrap();
        panic!("poison code_cache StdMutex");
    })
    .join();
    assert!(cache.cache.is_poisoned());

    // Subsequent fresh read and rebuild must recover from poisoning.
    assert!(cache.get_fresh("/tmp/root-c").is_some());
    let b4 = builds.clone();
    cache
        .get_or_rebuild_with("/tmp/root-d", move |_| {
            b4.fetch_add(1, Ordering::SeqCst);
            SymbolIndex::default()
        })
        .await
        .unwrap();
    assert_eq!(builds.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn workspace_path_confinement_rejects_external_paths_across_http_routes() {
    let proj = with_temp_project();
    let board = barkcli_core::models::Board::new("dev");
    barkcli_core::storage::board_file::write_board("dev", &board).unwrap();

    let outside = std::env::temp_dir().join(format!(
        "bark_server_ext_{}",
        uuid::Uuid::new_v4().simple()
    ));
    std::fs::create_dir_all(&outside).unwrap();
    let outside_md = outside.join("sample.md");
    std::fs::write(&outside_md, "# Sample\nSAMPLE_MARKER_TEXT\n").unwrap();

    // Also create a valid in-workspace skill directory to verify normal local install still works.
    let inside_skills = proj.root().join("local_skills");
    std::fs::create_dir_all(&inside_skills).unwrap();
    std::fs::write(
        inside_skills.join("inside_skill.md"),
        "---\nname: Inside Skill\n---\nAllowed local skill.\n",
    )
    .unwrap();

    let state = test_state(None);
    let app = Router::new()
        .route("/api/skills/install", post(install_skills_handler))
        .route("/api/open", post(open_file_handler))
        .route("/api/threads", post(create_thread_handler))
        .route("/api/gate/check", post(gate_check_handler))
        .route("/api/tasks/{task_id}/complete", post(complete_task_handler))
        .with_state(state);

    // 1. POST /api/skills/install rejects external source and writes nothing to .board/skills/
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/skills/install",
            serde_json::json!({ "source": outside.to_string_lossy() }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(json_body(res).await["error"].as_str().unwrap_or("").contains("outside the allowed workspace"));
    assert!(!proj.root().join(".board/skills/sample.md").exists());

    // 1b. POST /api/skills/install rejects dir traversal
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/skills/install",
            serde_json::json!({ "source": "local_skills", "dir": "../../etc" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);

    // 1c. POST /api/skills/install allows valid in-workspace local source
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/skills/install",
            serde_json::json!({ "source": "local_skills" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(proj.root().join(".board/skills/inside_skill.md").exists());

    // 2. POST /api/open rejects external absolute path
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/open",
            serde_json::json!({ "path": outside_md.to_string_lossy(), "editor": "finder" }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(json_body(res).await["error"].as_str().unwrap_or("").contains("outside the allowed workspace"));

    // 3. POST /api/threads rejects unregistered external project_root and creates no .board/threads/ there
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/threads",
            serde_json::json!({
                "text": "Investigate external dir",
                "mode": "plan_first",
                "project_root": outside.to_string_lossy()
            }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(json_body(res).await["error"].as_str().unwrap_or("").contains("outside the allowed workspace"));
    assert!(!outside.join(".board").exists());

    // 4. POST /api/gate/check rejects external path
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/gate/check",
            serde_json::json!({ "path": outside.to_string_lossy() }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(json_body(res).await["error"].as_str().unwrap_or("").contains("outside the allowed workspace"));

    // 5. POST /api/tasks/{task_id}/complete rejects external path
    let res = app
        .clone()
        .oneshot(post_json_request(
            "/api/tasks/task-1/complete",
            serde_json::json!({ "path": outside.to_string_lossy() }),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert!(json_body(res).await["error"].as_str().unwrap_or("").contains("outside the allowed workspace"));

    let _ = std::fs::remove_dir_all(outside);
}

#[tokio::test]
async fn git_commits_and_diff_handlers_return_bounded_commits_and_stats() {
    let project = with_temp_project();
    let dir = &project.dir;

    for (file, body, msg) in [
        ("one.rs", "pub fn one() {}\n", "feat: one"),
        ("two.rs", "pub fn two() {}\npub fn two_b() {}\n", "feat: two"),
        ("three.rs", "pub fn three() {}\n", "fix: three"),
    ] {
        std::fs::write(dir.join(file), body).unwrap();
        assert!(barkcli_core::util::git::git_command()
            .current_dir(dir)
            .args(["add", file])
            .output()
            .unwrap()
            .status
            .success());
        assert!(barkcli_core::util::git::git_command()
            .current_dir(dir)
            .args(["commit", "-q", "-m", msg])
            .output()
            .unwrap()
            .status
            .success());
    }

    let state = test_state(None);
    let app = Router::new()
        .route("/api/git/commits", get(git_commits_handler))
        .route("/api/git/diff/{sha}", get(git_diff_handler))
        .with_state(state);

    // GET /api/git/commits?limit=2 returns newest 2 commits
    let res = app
        .clone()
        .oneshot(get_request("/api/git/commits?limit=2"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let commits = json["commits"].as_array().unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0]["subject"], "fix: three");
    assert_eq!(commits[1]["subject"], "feat: two");

    // GET /api/git/diff/{sha} returns message, diff, files_changed, additions, deletions
    let sha = commits[1]["sha"].as_str().unwrap();
    let diff_res = app
        .clone()
        .oneshot(get_request(&format!("/api/git/diff/{sha}")))
        .await
        .unwrap();
    assert_eq!(diff_res.status(), StatusCode::OK);
    let diff_body = axum::body::to_bytes(diff_res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    let diff_json: serde_json::Value = serde_json::from_slice(&diff_body).unwrap();
    assert_eq!(diff_json["sha"], sha);
    assert_eq!(diff_json["files_changed"], serde_json::json!(["two.rs"]));
    assert_eq!(diff_json["additions"], 2);
    assert_eq!(diff_json["deletions"], 0);
    assert!(diff_json["message"].as_str().unwrap().contains("feat: two"));
    assert!(diff_json["diff"].as_str().unwrap().contains("pub fn two()"));

    // Missing SHA returns 400
    let missing = app
        .oneshot(get_request(
            "/api/git/diff/deadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
        ))
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
}

fn write_test_review_board(root: &std::path::Path, board_name: &str, cards: &[(&str, &str, &str)]) {
    let mut card_yaml = String::new();
    for (id, title, column) in cards {
        card_yaml.push_str(&format!(
            "  - id: {id}\n    title: {title}\n    column: {column}\n    priority: medium\n    labels: []\n    created_at: '2026-01-01T00:00:00Z'\n    updated_at: '2026-01-01T00:00:00Z'\n"
        ));
    }
    let yaml = format!(
        "title: Test Board\ncolumns:\n  - id: todo\n    name: To Do\n  - id: doing\n    name: Doing\n  - id: review\n    name: Review\n  - id: done\n    name: Done\ncards:\n{card_yaml}"
    );
    std::fs::write(root.join(format!("{board_name}.board")), yaml).unwrap();
}

fn git_in(root: &std::path::Path, args: &[&str]) {
    let out = barkcli_core::util::git::git_command()
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[tokio::test]
async fn review_queue_cache_matches_uncached_payload_and_serves_warm_from_memory() {
    let proj = with_temp_project();
    let root = proj.root();

    // Create a feature branch for card-1 with a real diff.
    git_in(root, &["checkout", "-q", "-b", "bark/card-1"]);
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn hello() -> u32 { 42 }\n").unwrap();
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-q", "-m", "add hello"]);
    git_in(root, &["checkout", "-q", "-"]);

    write_test_review_board(
        root,
        "main",
        &[
            ("card-1", "Review me", "review"),
            ("card-2", "In progress", "doing"),
            ("card-3", "Backlog", "todo"),
        ],
    );

    let board = barkcli_core::storage::board_file::read_board("main").unwrap();
    let expected_review_only =
        barkcli_core::commands::review_queue::build_queue(root, &board, "main", false).unwrap();
    let expected_all =
        barkcli_core::commands::review_queue::build_queue(root, &board, "main", true).unwrap();

    let state = test_state(None);
    let app = trust_router(state.clone());

    // 1. Cold request (all=false) triggers exactly one build_queue(..., true)
    let res1 = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=main"))
        .await
        .unwrap();
    assert_eq!(res1.status(), StatusCode::OK);
    let body1 = json_body(res1).await;
    assert_eq!(
        body1["items"],
        serde_json::to_value(&expected_review_only).unwrap()
    );
    assert_eq!(state.review_queue_cache.build_count(), 1);

    // 2. Warm request (all=true) served from memory without rebuilding
    let res2 = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=main&all=true"))
        .await
        .unwrap();
    assert_eq!(res2.status(), StatusCode::OK);
    let body2 = json_body(res2).await;
    assert_eq!(
        body2["items"],
        serde_json::to_value(&expected_all).unwrap()
    );
    assert_eq!(state.review_queue_cache.build_count(), 1);

    // 3. Warm request with limit=1 truncates in memory without rebuilding
    let res3 = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=main&all=true&limit=1"))
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::OK);
    let body3 = json_body(res3).await;
    assert_eq!(body3["items"].as_array().unwrap().len(), 1);
    assert_eq!(state.review_queue_cache.build_count(), 1);
}

#[tokio::test]
async fn review_queue_cache_single_flight_coalesces_concurrent_cold_requests() {
    let proj = with_temp_project();
    let root = proj.root();

    git_in(root, &["checkout", "-q", "-b", "bark/card-1"]);
    std::fs::write(root.join("feature.rs"), "pub fn work() {}\n").unwrap();
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-q", "-m", "work"]);
    git_in(root, &["checkout", "-q", "-"]);

    write_test_review_board(
        root,
        "main",
        &[
            ("card-1", "Needs review", "review"),
            ("card-2", "Doing work", "doing"),
        ],
    );

    let state = test_state(None);
    let app = trust_router(state.clone());

    // Fire simultaneous cold requests mimicking App.tsx, ReviewSurface.tsx,
    // WorkspaceSidebar.tsx, and ReviewQueuePanel.tsx.
    let (r1, r2, r3, r4) = tokio::join!(
        app.clone().oneshot(get_request("/api/review/queue?board=main")),
        app.clone().oneshot(get_request("/api/review/queue?board=main&all=true")),
        app.clone().oneshot(get_request("/api/review/queue?board=main")),
        app.clone().oneshot(get_request("/api/review/queue?board=main&all=true&limit=1")),
    );

    let b1 = json_body(r1.unwrap()).await;
    let b2 = json_body(r2.unwrap()).await;
    let b3 = json_body(r3.unwrap()).await;
    let b4 = json_body(r4.unwrap()).await;

    assert_eq!(b1["items"].as_array().unwrap().len(), 1);
    assert_eq!(b2["items"].as_array().unwrap().len(), 2);
    assert_eq!(b3["items"].as_array().unwrap().len(), 1);
    assert_eq!(b4["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        state.review_queue_cache.build_count(),
        1,
        "concurrent cold requests must coalesce into a single build_queue call"
    );
}

#[tokio::test]
async fn review_queue_cache_invalidates_on_board_receipt_and_branch_changes() {
    let proj = with_temp_project();
    let root = proj.root();

    git_in(root, &["checkout", "-q", "-b", "bark/card-1"]);
    std::fs::write(root.join("alpha.rs"), "pub fn a() {}\n").unwrap();
    git_in(root, &["add", "-A"]);
    git_in(root, &["commit", "-q", "-m", "commit 1"]);
    git_in(root, &["checkout", "-q", "-"]);

    write_test_review_board(root, "main", &[("card-1", "First card", "review")]);

    let state = test_state(None);
    let app = trust_router(state.clone());

    // Initial cold build
    let body0 = json_body(
        app.clone()
            .oneshot(get_request("/api/review/queue?board=main"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(body0["items"].as_array().unwrap().len(), 1);
    assert_eq!(body0["items"][0]["files"], 1);
    assert!(body0["items"][0]["receipt_id"].is_null());
    assert_eq!(state.review_queue_cache.build_count(), 1);

    // 1. Modify .board file -> must invalidate on next request
    write_test_review_board(
        root,
        "main",
        &[
            ("card-1", "First card", "review"),
            ("card-2", "Second card", "review"),
        ],
    );
    let body1 = json_body(
        app.clone()
            .oneshot(get_request("/api/review/queue?board=main"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(body1["items"].as_array().unwrap().len(), 2);
    assert_eq!(state.review_queue_cache.build_count(), 2);

    // 2. Add a receipt under .board/receipts -> must invalidate on next request
    let receipt = barkcli_core::receipt::builder::build(
        barkcli_core::receipt::builder::ReceiptInput {
            card_id: "card-1".into(),
            card_title: "First card".into(),
            card_description: None,
            task_id: None,
            run_id: Some("run-1".into()),
            thread_id: None,
            agent: Default::default(),
            workspace: barkcli_core::receipt::WorkspaceEvidence {
                branch: Some("bark/card-1".into()),
                ..Default::default()
            },
            diff: Default::default(),
            gate: None,
            guard: None,
            review: Default::default(),
            created_at: None,
        },
    );
    let receipt = barkcli_core::receipt::save_receipt(root, receipt).unwrap();

    let body2 = json_body(
        app.clone()
            .oneshot(get_request("/api/review/queue?board=main"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(state.review_queue_cache.build_count(), 3);
    let card1 = body2["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["card_id"] == "card-1")
        .unwrap();
    assert_eq!(card1["receipt_id"], receipt.id);

    // 3. Advance git branch ref -> must invalidate on next request
    git_in(root, &["checkout", "-q", "bark/card-1"]);
    std::fs::write(root.join("beta.rs"), "pub fn b() {}\n").unwrap();
    git_in(root, &["add", "beta.rs"]);
    git_in(root, &["commit", "-q", "-m", "commit 2"]);
    git_in(root, &["checkout", "-q", "-"]);

    let res3 = app
        .clone()
        .oneshot(get_request("/api/review/queue?board=main"))
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::OK);
    let body3 = json_body(res3).await;
    assert_eq!(state.review_queue_cache.build_count(), 4);
    let card1_after = body3["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["card_id"] == "card-1")
        .unwrap();
    assert_eq!(card1_after["files"], 2);
}

#[tokio::test]
async fn review_queue_cache_evicts_stale_projects_and_respects_ttl() {
    let proj = with_temp_project();
    let root_a = proj.root().to_path_buf();
    write_test_review_board(&root_a, "main", &[("card-a", "A", "review")]);

    let root_b = std::env::temp_dir().join(format!(
        "bark_server_evict_b_{}_{}",
        std::process::id(),
        TEMP_PROJECT_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(root_b.join(".board")).unwrap();
    write_test_review_board(&root_b, "main", &[("card-b", "B", "review")]);

    let cache = Arc::new(ReviewQueueCache::with_ttl(Duration::from_millis(25)));
    let (fp_a, _) = compute_project_fingerprint(&root_a);
    let (fp_b, _) = compute_project_fingerprint(&root_b);

    let _ = cache
        .get_or_build_board_queue(&root_a, "main", true, fp_a)
        .await
        .unwrap();
    let _ = cache
        .get_or_build_board_queue(&root_b, "main", true, fp_b)
        .await
        .unwrap();
    assert_eq!(cache.build_count(), 2);
    assert_eq!(cache.cached_project_roots().len(), 2);

    // Evict root_b
    cache.retain_projects(&[root_a.clone()]);
    let remaining = cache.cached_project_roots();
    assert_eq!(remaining.len(), 1);
    assert!(remaining.contains(&canonicalize_or_self(&root_a)));

    // Wait past TTL -> same fingerprint must still trigger a rebuild
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _ = cache
        .get_or_build_board_queue(&root_a, "main", true, fp_a)
        .await
        .unwrap();
    assert_eq!(cache.build_count(), 3);

    let _ = std::fs::remove_dir_all(&root_b);
}

#[tokio::test]
async fn review_queue_background_refresher_warms_and_refreshes_on_reload() {
    let proj = with_temp_project();
    let root = proj.root();
    write_test_review_board(root, "main", &[("card-1", "Initial", "review")]);

    let state = test_state(None);
    let bg_state = state.clone();
    let bg_handle = tokio::spawn(async move {
        review_queue_refresher_loop_with_debounce(bg_state, Duration::from_millis(25)).await;
    });

    // Wait for startup warmup to populate cache for THIS project. Warmup also
    // indexes recent projects listed on the machine, so count builds per root
    // instead of using the global build counter.
    for _ in 0..40 {
        if state.review_queue_cache.build_count_for(root) >= 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let warm_builds = state.review_queue_cache.build_count_for(root);
    assert!(warm_builds >= 1, "startup warmup must pre-build cache");

    // HTTP request should hit the warmed cache with 0 extra builds
    let app = trust_router(state.clone());
    let body = json_body(
        app.clone()
            .oneshot(get_request("/api/review/queue?board=main"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
    assert_eq!(state.review_queue_cache.build_count_for(root), warm_builds);

    // Modify board and broadcast reload; background loop should debounce & refresh
    write_test_review_board(
        root,
        "main",
        &[
            ("card-1", "Initial", "review"),
            ("card-2", "Added", "review"),
        ],
    );
    let _ = state.tx.send("reload".to_string());
    let _ = state.tx.send("reload".to_string());

    for _ in 0..40 {
        if state.review_queue_cache.build_count_for(root) > warm_builds {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let after_reload_builds = state.review_queue_cache.build_count_for(root);
    assert!(
        after_reload_builds > warm_builds,
        "background refresher must rebuild dirty project after reload"
    );

    // Next HTTP request serves updated data from memory with 0 extra builds
    let body2 = json_body(
        app.oneshot(get_request("/api/review/queue?board=main"))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(body2["items"].as_array().unwrap().len(), 2);
    assert_eq!(state.review_queue_cache.build_count_for(root), after_reload_builds);

    bg_handle.abort();
}

#[tokio::test]
async fn review_queue_warm_all_projects_latency_under_10ms() {
    let proj = with_temp_project();
    let root = proj.root();

    for i in 1..=5 {
        let branch = format!("bark/card-{i}");
        git_in(root, &["checkout", "-q", "-b", &branch]);
        std::fs::write(
            root.join(format!("mod_{i}.rs")),
            format!("pub fn f_{i}() -> usize {{ {i} }}\n"),
        )
        .unwrap();
        git_in(root, &["add", "-A"]);
        git_in(root, &["commit", "-q", "-m", &format!("card {i}")]);
        git_in(root, &["checkout", "-q", "-"]);
    }

    write_test_review_board(
        root,
        "main",
        &[
            ("card-1", "Card 1", "review"),
            ("card-2", "Card 2", "review"),
            ("card-3", "Card 3", "review"),
            ("card-4", "Card 4", "doing"),
            ("card-5", "Card 5", "review"),
        ],
    );

    let state = test_state(None);
    let app = trust_router(state.clone());

    let cold_start = Instant::now();
    let cold_res = app
        .clone()
        .oneshot(get_request("/api/review/queue?all_projects=true"))
        .await
        .unwrap();
    assert_eq!(cold_res.status(), StatusCode::OK);
    let cold_ms = cold_start.elapsed().as_secs_f64() * 1000.0;
    let cold_builds = state.review_queue_cache.build_count();

    let mut warm_times_ms = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        let res = app
            .clone()
            .oneshot(get_request("/api/review/queue?all_projects=true"))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        warm_times_ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    warm_times_ms.sort_by(|a, b| a.total_cmp(b));
    let median_warm_ms = warm_times_ms[warm_times_ms.len() / 2];
    eprintln!(
        "review_queue benchmark: cold={cold_ms:.2}ms, warm_median={median_warm_ms:.2}ms (builds={})",
        state.review_queue_cache.build_count()
    );

    assert_eq!(
        state.review_queue_cache.build_count(),
        cold_builds,
        "warm all_projects requests must not invoke build_queue"
    );
    assert!(
        median_warm_ms < 10.0,
        "expected sub-10ms warm all_projects response, got median {median_warm_ms:.2}ms (cold: {cold_ms:.2}ms)"
    );
}
