mod common;

use barkcli_kernel::retry::FailureCode;
use barkcli_runtime::model::*;
use barkcli_runtime::provider::openai::{Flavor, OpenAiProvider};
use barkcli_runtime::provider::{Delta, Provider};
use common::*;
use serde_json::json;

fn req() -> ModelRequest {
    ModelRequest {
        model: "m".into(),
        system: "sys".into(),
        messages: vec![Message { role: Role::User, content: vec![ContentBlock::Text { text: "hi".into() }] }],
        tools: vec![ToolSpec { name: "read".into(), description: "Read".into(), input_schema: json!({"type":"object"}) }],
        max_tokens: 1000,
        effort: Effort::High,
        allow_tools: true,
    }
}

async fn run(p: &OpenAiProvider, r: &ModelRequest) -> Result<ModelResponse, barkcli_kernel::retry::LlmFailure> {
    let mut sink = |_d: Delta| {};
    p.complete(r, &mut sink).await
}

#[tokio::test]
async fn openai_streams_text_and_usage() {
    let (url, cap) = serve(vec![oai(&[
        json!({"id":"c1","choices":[{"index":0,"delta":{"role":"assistant","content":"hel"}}]}),
        json!({"id":"c1","choices":[{"index":0,"delta":{"content":"lo"}}]}),
        json!({"id":"c1","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}),
        json!({"id":"c1","choices":[],"usage":{"prompt_tokens":1000,"completion_tokens":7,"prompt_tokens_details":{"cached_tokens":800}}}),
    ])]).await;
    let p = OpenAiProvider::new(url, Some("k".into()), Flavor::Plain);
    let r = run(&p, &req()).await.unwrap();
    assert_eq!(r.content, vec![ContentBlock::Text { text: "hello".into() }]);
    assert_eq!(r.stop_reason, StopReason::EndTurn);
    assert_eq!((r.usage.input_uncached, r.usage.input_cached, r.usage.output), (200, 800, 7));
    let body = cap.bodies.lock().unwrap()[0].clone();
    assert_eq!(body["stream"], true);
    assert_eq!(body["messages"][0], json!({"role":"system","content":"sys"}));
    assert_eq!(body["tools"][0]["type"], "function");
    assert_eq!(body["tools"][0]["function"]["parameters"]["type"], "object");
    let h = cap.headers.lock().unwrap()[0].clone();
    assert_eq!(h.get("authorization").unwrap(), "Bearer k");
}

#[tokio::test]
async fn openai_reassembles_parallel_tool_calls_and_deepseek_usage() {
    let (url, _) = serve(vec![oai(&[
        json!({"id":"c","choices":[{"index":0,"delta":{"reasoning_content":"think "}}]}),
        json!({"id":"c","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_a","type":"function","function":{"name":"read","arguments":"{\"pa"}}]}}]}),
        json!({"id":"c","choices":[{"index":0,"delta":{"tool_calls":[{"index":1,"id":"call_b","type":"function","function":{"name":"search","arguments":"{\"pattern\":\"x\"}"}}]}}]}),
        json!({"id":"c","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"/a\"}"}}]}}]}),
        json!({"id":"c","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":100,"completion_tokens":9,"prompt_cache_hit_tokens":64,"prompt_cache_miss_tokens":36}}),
    ])]).await;
    let r = run(&OpenAiProvider::new(url, Some("k".into()), Flavor::Plain), &req()).await.unwrap();
    assert_eq!(r.stop_reason, StopReason::ToolUse);
    assert_eq!(r.content[0], ContentBlock::Thinking { thinking: "think ".into(), signature: String::new() });
    assert_eq!(r.content[1], ContentBlock::ToolUse { id: "call_a".into(), name: "read".into(), input: json!({"path":"/a"}) });
    assert_eq!(r.content[2], ContentBlock::ToolUse { id: "call_b".into(), name: "search".into(), input: json!({"pattern":"x"}) });
    assert_eq!((r.usage.input_uncached, r.usage.input_cached), (36, 64));
}

#[tokio::test]
async fn openai_passes_back_reasoning_content_on_tool_turns() {
    let (url, cap) = serve(vec![oai(&[json!({"id":"c","choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]})])]).await;
    let mut r = req();
    r.messages.push(Message { role: Role::Assistant, content: vec![
        ContentBlock::Thinking { thinking: "plan it".into(), signature: String::new() },
        ContentBlock::Text { text: "reading".into() },
        ContentBlock::ToolUse { id: "call_a".into(), name: "read".into(), input: json!({"path":"/a"}) },
    ]});
    r.messages.push(Message { role: Role::User, content: vec![
        ContentBlock::ToolResult { tool_use_id: "call_a".into(), content: "data".into(), is_error: false },
        ContentBlock::Text { text: "and then?".into() },
    ]});
    run(&OpenAiProvider::new(url, None, Flavor::Plain), &r).await.unwrap();
    let body = cap.bodies.lock().unwrap()[0].clone();
    let msgs = body["messages"].as_array().unwrap();
    assert_eq!(msgs[2]["role"], "assistant");
    assert_eq!(msgs[2]["reasoning_content"], "plan it");
    assert_eq!(msgs[2]["content"], "reading");
    assert_eq!(msgs[2]["tool_calls"][0]["function"]["arguments"], "{\"path\":\"/a\"}");
    assert_eq!(msgs[3], json!({"role":"tool","tool_call_id":"call_a","content":"data"}));
    assert_eq!(msgs[4], json!({"role":"user","content":"and then?"}));
    assert!(cap.headers.lock().unwrap()[0].get("authorization").is_none(), "no key → no auth header (e.g. Ollama)");
}

#[tokio::test]
async fn openai_flavors_encode_effort() {
    let (url, cap) = serve(vec![oai(&[json!({"id":"c","choices":[{"index":0,"delta":{"content":"ok"},"finish_reason":"stop"}]})])]).await;
    run(&OpenAiProvider::new(url.clone(), None, Flavor::OpenAi), &req()).await.unwrap();
    run(&OpenAiProvider::new(url.clone(), None, Flavor::OpenRouter), &req()).await.unwrap();
    run(&OpenAiProvider::new(url, None, Flavor::Plain), &req()).await.unwrap();
    let b = cap.bodies.lock().unwrap().clone();
    assert_eq!(b[0]["reasoning_effort"], "high");
    assert_eq!(b[1]["reasoning"]["effort"], "high");
    assert!(b[2].get("reasoning_effort").is_none() && b[2].get("reasoning").is_none());
}

#[tokio::test]
async fn openai_maps_errors() {
    let (url, _) = serve(vec![Scripted { status: 429, headers: vec![("retry-after".into(), "2".into())], body: "{}".into() }]).await;
    let err = run(&OpenAiProvider::new(url, None, Flavor::Plain), &req()).await.unwrap_err();
    assert_eq!((err.code, err.retry_after_ms), (FailureCode::RateLimited, Some(2000)));
    let (url, _) = serve(vec![Scripted { status: 400, headers: vec![], body: r#"{"error":{"message":"This model's maximum context length is 8192 tokens"}}"#.into() }]).await;
    let err = run(&OpenAiProvider::new(url, None, Flavor::Plain), &req()).await.unwrap_err();
    assert_eq!(err.code, FailureCode::ContextOverflow);
}

#[test]
fn openai_flavor_uses_max_completion_tokens() {
    let b = OpenAiProvider::new("http://x".into(), None, Flavor::OpenAi).body(&req());
    assert_eq!(b["max_completion_tokens"], 1000);
    assert!(b.get("max_tokens").is_none());
    let plain = OpenAiProvider::new("http://x".into(), None, Flavor::Plain).body(&req());
    assert_eq!(plain["max_tokens"], 1000, "Ollama/DeepSeek chat keep max_tokens");
}
