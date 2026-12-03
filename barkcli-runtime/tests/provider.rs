mod common;

use barkcli_kernel::retry::FailureCode;
use barkcli_runtime::model::*;
use barkcli_runtime::provider::anthropic::{AnthropicProvider, Dialect};
use barkcli_runtime::provider::{Delta, Provider};
use common::*;
use serde_json::json;

fn req(effort: Effort) -> ModelRequest {
    ModelRequest {
        model: "deepseek-v4-flash".into(),
        system: "You are barkcli.".into(),
        messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: "hi".into() }] }],
        tools: vec![ToolSpec { name: "read".into(), description: "Read a file".into(), input_schema: json!({"type":"object"}) }],
        max_tokens: 4096,
        effort,
        allow_tools: true,
    }
}

async fn complete(p: &AnthropicProvider, r: &ModelRequest) -> Result<ModelResponse, barkcli_kernel::retry::LlmFailure> {
    let mut sink = |_d: Delta| {};
    p.complete(r, &mut sink).await
}

#[tokio::test]
async fn streams_text_and_usage() {
    let (url, _) = serve(vec![text_response("msg_1", "hello world")]).await;
    let p = AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek);
    let mut deltas = String::new();
    let mut sink = |d: Delta| {
        if let Delta::Text(t) = d {
            deltas.push_str(&t);
        }
    };
    let r = p.complete(&req(Effort::Max), &mut sink).await.unwrap();
    assert_eq!(r.content, vec![ContentBlock::Text { text: "hello world".into() }]);
    assert_eq!(deltas, "hello world");
    assert_eq!(r.stop_reason, StopReason::EndTurn);
    assert_eq!(r.request_id.as_deref(), Some("msg_1"));
    assert_eq!((r.usage.input_uncached, r.usage.input_cached, r.usage.output), (10, 90, 5));
}

#[tokio::test]
async fn reassembles_tool_use_json_across_deltas() {
    let (url, _) = serve(vec![tool_response("m", "tu_1", "read", json!({"path":"/tmp/x","n":2}))]).await;
    let p = AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek);
    let r = complete(&p, &req(Effort::High)).await.unwrap();
    assert_eq!(r.stop_reason, StopReason::ToolUse);
    assert_eq!(r.content, vec![ContentBlock::ToolUse { id: "tu_1".into(), name: "read".into(), input: json!({"path":"/tmp/x","n":2}) }]);
}

#[tokio::test]
async fn preserves_thinking_and_signature() {
    let s = ok(&[
        ("message_start", json!({"type":"message_start","message":{"id":"m","usage":{"input_tokens":1}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"let me "}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"look"}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig=="}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("content_block_start", json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t","name":"read","input":{}}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{}"}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":1})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":3}})),
        ("message_stop", json!({"type":"message_stop"})),
    ]);
    let (url, _) = serve(vec![s]).await;
    let p = AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek);
    let r = complete(&p, &req(Effort::Max)).await.unwrap();
    assert_eq!(r.content[0], ContentBlock::Thinking { thinking: "let me look".into(), signature: "sig==".into() });
    assert!(matches!(r.content[1], ContentBlock::ToolUse { .. }));
}

#[tokio::test]
async fn request_body_shape() {
    let (url, cap) = serve(vec![text_response("m", "ok")]).await;
    let ds = AnthropicProvider::new(url.clone(), "secret-key".into(), Dialect::DeepSeek);
    let mut r = req(Effort::Max);
    r.messages.push(Message {
        role: Role::Assistant,
        content: vec![
            ContentBlock::Thinking { thinking: "t".into(), signature: "s".into() },
            ContentBlock::ToolUse { id: "x".into(), name: "read".into(), input: json!({}) },
        ],
    });
    r.messages.push(Message { role: Role::User, content: vec![ContentBlock::ToolResult { tool_use_id: "x".into(), content: "data".into(), is_error: false }] });
    complete(&ds, &r).await.unwrap();
    let body = cap.bodies.lock().unwrap()[0].clone();
    assert_eq!(body["stream"], true);
    assert_eq!(body["model"], "deepseek-v4-flash");
    assert_eq!(body["system"][0]["text"], "You are barkcli.");
    assert_eq!(body["tools"][0]["input_schema"]["type"], "object");
    assert_eq!(body["output_config"]["effort"], "max");
    assert_eq!(body["messages"][1]["content"][0], json!({"type":"thinking","thinking":"t","signature":"s"}));
    assert_eq!(body["messages"][2]["content"][0]["type"], "tool_result");
    let h = cap.headers.lock().unwrap()[0].clone();
    assert_eq!(h.get("x-api-key").unwrap(), "secret-key");
    assert!(h.get("anthropic-version").is_some());

    let an = AnthropicProvider::new(url.clone(), "k".into(), Dialect::Anthropic);
    complete(&an, &req(Effort::High)).await.unwrap();
    let body = cap.bodies.lock().unwrap()[1].clone();
    assert_eq!(body["thinking"]["type"], "enabled");
    assert!(body["thinking"]["budget_tokens"].as_u64().unwrap() < 4096);
    assert!(body.get("output_config").is_none());

    complete(&ds, &req(Effort::Off)).await.unwrap();
    let body = cap.bodies.lock().unwrap()[2].clone();
    assert_eq!(body["thinking"]["type"], "disabled");
}

#[tokio::test]
async fn maps_http_errors() {
    let cases = vec![
        (429, vec![("retry-after".to_string(), "3".to_string())], "{}", FailureCode::RateLimited, Some(3000)),
        (529, vec![], "{}", FailureCode::Overloaded, None),
        (503, vec![], "{}", FailureCode::Overloaded, None),
        (401, vec![], "{}", FailureCode::Auth, None),
        (400, vec![], r#"{"error":{"message":"prompt is too long: 300000 tokens"}}"#, FailureCode::ContextOverflow, None),
        (400, vec![], r#"{"error":{"message":"bad field"}}"#, FailureCode::InvalidRequest, None),
    ];
    for (status, headers, body, code, retry) in cases {
        let (url, _) = serve(vec![Scripted { status, headers, body: body.into() }]).await;
        let p = AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek);
        let err = complete(&p, &req(Effort::High)).await.unwrap_err();
        assert_eq!(err.code, code, "status {status}");
        assert_eq!(err.retry_after_ms, retry, "status {status}");
        assert_eq!(err.status, Some(status));
    }
    let s = ok(&[("error", json!({"type":"error","error":{"type":"overloaded_error","message":"busy"}}))]);
    let (url, _) = serve(vec![s]).await;
    let err = complete(&AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek), &req(Effort::High)).await.unwrap_err();
    assert_eq!(err.code, FailureCode::Overloaded);
}

#[tokio::test]
async fn truncated_stream_is_a_network_failure() {
    let s = ok(&[("message_start", json!({"type":"message_start","message":{"id":"m","usage":{"input_tokens":1}}}))]);
    let (url, _) = serve(vec![s]).await;
    let err = complete(&AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek), &req(Effort::High)).await.unwrap_err();
    assert_eq!(err.code, FailureCode::Network);
}

#[tokio::test]
async fn malformed_tool_json_is_kept_not_panicked() {
    let s = ok(&[
        ("message_start", json!({"type":"message_start","message":{"id":"m","usage":{"input_tokens":1}}})),
        ("content_block_start", json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t","name":"read","input":{}}})),
        ("content_block_delta", json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\": "}})),
        ("content_block_stop", json!({"type":"content_block_stop","index":0})),
        ("message_delta", json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":1}})),
        ("message_stop", json!({"type":"message_stop"})),
    ]);
    let (url, _) = serve(vec![s]).await;
    let r = complete(&AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek), &req(Effort::High)).await.unwrap();
    let ContentBlock::ToolUse { input, .. } = &r.content[0] else { panic!() };
    assert_eq!(input["__invalid_json"], "{\"path\": ");
}

#[tokio::test]
async fn unreachable_server_is_network_failure() {
    let p = AnthropicProvider::new("http://127.0.0.1:1".into(), "k".into(), Dialect::DeepSeek);
    let err = complete(&p, &req(Effort::High)).await.unwrap_err();
    assert_eq!(err.code, FailureCode::Network);
}

#[tokio::test]
async fn anthropic_dialect_sets_cache_breakpoints_deepseek_does_not() {
    let (url, cap) = serve(vec![text_response("m", "ok")]).await;
    complete(&AnthropicProvider::new(url.clone(), "k".into(), Dialect::Anthropic), &req(Effort::High)).await.unwrap();
    let body = cap.bodies.lock().unwrap()[0].clone();
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    let last_msg = body["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last_msg["content"].as_array().unwrap().last().unwrap()["cache_control"]["type"], "ephemeral");
    complete(&AnthropicProvider::new(url, "k".into(), Dialect::DeepSeek), &req(Effort::High)).await.unwrap();
    let body = cap.bodies.lock().unwrap()[1].clone();
    assert!(!body.to_string().contains("cache_control"), "DeepSeek caches prefixes automatically");
}

#[test]
fn anthropic_thinking_budget_leaves_room_for_output() {
    let p = AnthropicProvider::new("http://x".into(), "k".into(), Dialect::Anthropic);
    let mut r = req(Effort::Max);
    r.max_tokens = 32_000;
    let b = p.body(&r)["thinking"]["budget_tokens"].as_u64().unwrap();
    assert!(b + 4_096 <= 32_000, "budget {b} leaves no room for the answer");
}
