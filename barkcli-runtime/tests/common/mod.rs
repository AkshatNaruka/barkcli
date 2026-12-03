//! Local mock of the Anthropic Messages streaming endpoint.
#![allow(dead_code)]
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, Response, StatusCode};
use axum::routing::post;
use axum::Router;

#[derive(Clone)]
pub struct Scripted {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

#[derive(Clone, Default)]
pub struct Captured {
    pub bodies: Arc<Mutex<Vec<serde_json::Value>>>,
    pub headers: Arc<Mutex<Vec<HeaderMap>>>,
}

#[derive(Clone)]
struct AppState {
    script: Arc<Mutex<Vec<Scripted>>>,
    captured: Captured,
}

async fn handler(State(st): State<AppState>, headers: HeaderMap, body: String) -> Response<Body> {
    st.captured.bodies.lock().unwrap().push(serde_json::from_str(&body).unwrap_or(serde_json::Value::Null));
    st.captured.headers.lock().unwrap().push(headers);
    let next = {
        let mut s = st.script.lock().unwrap();
        if s.len() > 1 { s.remove(0) } else { s[0].clone() }
    };
    let mut resp = Response::builder().status(StatusCode::from_u16(next.status).unwrap());
    resp = resp.header("content-type", if next.status == 200 { "text/event-stream" } else { "application/json" });
    for (k, v) in &next.headers {
        resp = resp.header(k.as_str(), v.as_str());
    }
    resp.body(Body::from(next.body)).unwrap()
}

/// Serve `script` (responses consumed in order; the last repeats). Returns base URL.
pub async fn serve(script: Vec<Scripted>) -> (String, Captured) {
    let captured = Captured::default();
    let state = AppState { script: Arc::new(Mutex::new(script)), captured: captured.clone() };
    let app = Router::new()
        .route("/v1/messages", post(handler))
        .route("/chat/completions", post(handler))
        .route("/v1/chat/completions", post(handler))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (format!("http://{addr}"), captured)
}

pub fn ok(events: &[(&str, serde_json::Value)]) -> Scripted {
    let mut body = String::new();
    for (name, data) in events {
        body.push_str(&format!("event: {name}\ndata: {data}\n\n"));
    }
    Scripted { status: 200, headers: vec![], body }
}

pub fn text_response(id: &str, text: &str) -> Scripted {
    use serde_json::json;
    ok(&[
        ("message_start", json!({"type":"message_start","message":{"id":id,"usage":{"input_tokens":10,"cache_read_input_tokens":90,"output_tokens":0}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":text}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":5}})),
        ("message_stop", json!({"type":"message_stop"})),
    ])
}

pub fn tool_response(id: &str, tool_id: &str, name: &str, input: serde_json::Value) -> Scripted {
    use serde_json::json;
    let raw = input.to_string();
    let (a, b) = raw.split_at(raw.len() / 2);
    ok(&[
        ("message_start", json!({"type":"message_start","message":{"id":id,"usage":{"input_tokens":10,"output_tokens":0}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":tool_id,"name":name,"input":{}}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":a}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":b}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":7}})),
        ("message_stop", json!({"type":"message_stop"})),
    ])
}

/// OpenAI-style data-only SSE stream ending with [DONE].
pub fn oai(chunks: &[serde_json::Value]) -> Scripted {
    let mut body = String::new();
    for c in chunks {
        body.push_str(&format!("data: {c}\n\n"));
    }
    body.push_str("data: [DONE]\n\n");
    Scripted { status: 200, headers: vec![], body }
}
