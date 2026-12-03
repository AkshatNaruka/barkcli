//! OpenAI Chat Completions streaming client — OpenAI, OpenRouter, Ollama and
//! DeepSeek's chat API (spec §4.1 `openai-compat`). One attempt per call.

use std::collections::BTreeMap;

use futures_util::StreamExt;
use serde_json::{json, Value};

use barkcli_kernel::retry::{FailureCode, LlmFailure};
use barkcli_kernel::tool::BoxFut;

use super::anthropic::map_status;
use super::sse::SseParser;
use super::{Delta, Provider};
use crate::model::{ContentBlock, Effort, Message, ModelRequest, ModelResponse, Role, StopReason, Usage};

/// How (if at all) reasoning effort is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// `reasoning_effort: low|medium|high`.
    OpenAi,
    /// `reasoning: {effort}`.
    OpenRouter,
    /// Not sent (Ollama, DeepSeek chat, generic servers).
    Plain,
}

pub struct OpenAiProvider {
    base_url: String,
    api_key: Option<String>,
    flavor: Flavor,
    http: reqwest::Client,
}

fn failure(code: FailureCode, status: Option<u16>, message: impl Into<String>) -> LlmFailure {
    LlmFailure { code, status, retry_after_ms: None, request_id: None, message: message.into() }
}

fn effort_word(e: Effort) -> Option<&'static str> {
    match e {
        Effort::Off => None,
        Effort::Low => Some("low"),
        Effort::High | Effort::Max => Some("high"),
    }
}

/// Map provider-neutral messages to Chat Completions messages.
pub fn to_chat_messages(system: &str, messages: &[Message]) -> Vec<Value> {
    let mut out = Vec::new();
    if !system.is_empty() {
        out.push(json!({ "role": "system", "content": system }));
    }
    for m in messages {
        match m.role {
            Role::Assistant => {
                let mut text = String::new();
                let mut reasoning = String::new();
                let mut calls = Vec::new();
                for b in &m.content {
                    match b {
                        ContentBlock::Text { text: t } => text.push_str(t),
                        ContentBlock::Thinking { thinking, .. } => reasoning.push_str(thinking),
                        ContentBlock::ToolUse { id, name, input } => calls.push(json!({
                            "id": id, "type": "function",
                            "function": { "name": name, "arguments": input.to_string() }
                        })),
                        ContentBlock::ToolResult { .. } => {}
                    }
                }
                let mut msg = json!({ "role": "assistant", "content": if text.is_empty() && !calls.is_empty() { Value::Null } else { Value::String(text) } });
                if !reasoning.is_empty() {
                    // DeepSeek requires reasoning_content back on tool-call turns.
                    msg["reasoning_content"] = Value::String(reasoning);
                }
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                out.push(msg);
            }
            Role::User => {
                let mut text = Vec::new();
                for b in &m.content {
                    match b {
                        ContentBlock::ToolResult { tool_use_id, content, .. } => {
                            out.push(json!({ "role": "tool", "tool_call_id": tool_use_id, "content": content }));
                        }
                        ContentBlock::Text { text: t } => text.push(t.as_str()),
                        _ => {}
                    }
                }
                if !text.is_empty() {
                    out.push(json!({ "role": "user", "content": text.join("\n\n") }));
                }
            }
        }
    }
    out
}

impl OpenAiProvider {
    pub fn new(base_url: String, api_key: Option<String>, flavor: Flavor) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key: api_key.filter(|k| !k.is_empty()),
            flavor,
            http: reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new()),
        }
    }

    pub fn body(&self, req: &ModelRequest) -> Value {
        let mut body = json!({
            "model": req.model,
            "stream": true,
            "stream_options": { "include_usage": true },
            "messages": to_chat_messages(&req.system, &req.messages),
        });
        // OpenAI reasoning models reject `max_tokens`; other servers expect it.
        let limit_key = if self.flavor == Flavor::OpenAi { "max_completion_tokens" } else { "max_tokens" };
        body[limit_key] = json!(req.max_tokens);
        if !req.tools.is_empty() {
            body["tools"] = Value::Array(
                req.tools
                    .iter()
                    .map(|t| json!({ "type": "function", "function": { "name": t.name, "description": t.description, "parameters": t.input_schema } }))
                    .collect(),
            );
            if !req.allow_tools {
                body["tool_choice"] = json!("none");
            }
        }
        if let Some(word) = effort_word(req.effort) {
            match self.flavor {
                Flavor::OpenAi => body["reasoning_effort"] = json!(word),
                Flavor::OpenRouter => body["reasoning"] = json!({ "effort": word }),
                Flavor::Plain => {}
            }
        }
        body
    }

    async fn run(&self, req: &ModelRequest, on_delta: &mut (dyn FnMut(Delta) + Send)) -> Result<ModelResponse, LlmFailure> {
        let mut rb = self.http.post(format!("{}/chat/completions", self.base_url)).header("content-type", "application/json");
        if let Some(key) = &self.api_key {
            rb = rb.bearer_auth(key);
        }
        let resp = rb.json(&self.body(req)).send().await.map_err(|e| {
            failure(if e.is_timeout() { FailureCode::Timeout } else { FailureCode::Network }, None, e.to_string())
        })?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            let retry_after_ms = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<f64>().ok())
                .map(|s| (s * 1000.0) as u64);
            let text = resp.text().await.unwrap_or_default();
            let mut f = map_status(status, &text);
            f.retry_after_ms = retry_after_ms;
            return Err(f);
        }
        let mut st = State::default();
        let mut parser = SseParser::default();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| failure(FailureCode::Network, Some(status), e.to_string()))?;
            for ev in parser.push(&chunk) {
                if ev.data.trim() == "[DONE]" {
                    return st.finish();
                }
                let v: Value = serde_json::from_str(&ev.data)
                    .map_err(|e| failure(FailureCode::Other, Some(status), format!("bad stream json: {e}")))?;
                st.apply(&v, on_delta)?;
            }
        }
        if st.finish_reason.is_some() {
            return st.finish();
        }
        Err(failure(FailureCode::Network, Some(status), "stream ended before completion"))
    }
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    args: String,
}

#[derive(Default)]
struct State {
    id: Option<String>,
    text: String,
    reasoning: String,
    calls: BTreeMap<u64, Call>,
    finish_reason: Option<String>,
    usage: Usage,
}

impl State {
    fn apply(&mut self, v: &Value, on_delta: &mut (dyn FnMut(Delta) + Send)) -> Result<(), LlmFailure> {
        if let Some(err) = v.get("error") {
            return Err(failure(FailureCode::Overloaded, None, err["message"].as_str().unwrap_or("stream error").to_string()));
        }
        if self.id.is_none() {
            self.id = v["id"].as_str().map(str::to_string);
        }
        if let Some(u) = v.get("usage").filter(|u| !u.is_null()) {
            let prompt = u["prompt_tokens"].as_u64().unwrap_or(0);
            let cached = u["prompt_cache_hit_tokens"].as_u64().or_else(|| u["prompt_tokens_details"]["cached_tokens"].as_u64()).unwrap_or(0);
            self.usage.input_cached = cached;
            self.usage.input_uncached = u["prompt_cache_miss_tokens"].as_u64().unwrap_or(prompt.saturating_sub(cached));
            self.usage.output = u["completion_tokens"].as_u64().unwrap_or(0);
        }
        let Some(choice) = v["choices"].get(0) else { return Ok(()) };
        let d = &choice["delta"];
        if let Some(t) = d["content"].as_str() {
            self.text.push_str(t);
            on_delta(Delta::Text(t.to_string()));
        }
        if let Some(t) = d["reasoning_content"].as_str().or_else(|| d["reasoning"].as_str()) {
            self.reasoning.push_str(t);
            on_delta(Delta::Thinking(t.to_string()));
        }
        if let Some(calls) = d["tool_calls"].as_array() {
            for c in calls {
                let index = c["index"].as_u64().unwrap_or(0);
                let entry = self.calls.entry(index).or_default();
                if let Some(id) = c["id"].as_str() {
                    entry.id = id.to_string();
                }
                if let Some(name) = c["function"]["name"].as_str() {
                    entry.name.push_str(name);
                }
                if let Some(args) = c["function"]["arguments"].as_str() {
                    entry.args.push_str(args);
                    on_delta(Delta::ToolInput { index: index as usize, partial: args.to_string() });
                }
            }
        }
        if let Some(r) = choice["finish_reason"].as_str() {
            self.finish_reason = Some(r.to_string());
        }
        Ok(())
    }

    fn finish(self) -> Result<ModelResponse, LlmFailure> {
        let mut content = Vec::new();
        if !self.reasoning.is_empty() {
            content.push(ContentBlock::Thinking { thinking: self.reasoning, signature: String::new() });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::Text { text: self.text });
        }
        let has_calls = !self.calls.is_empty();
        for (_, c) in self.calls {
            let input = if c.args.trim().is_empty() {
                json!({})
            } else {
                serde_json::from_str(&c.args).unwrap_or_else(|_| json!({ "__invalid_json": c.args }))
            };
            content.push(ContentBlock::ToolUse { id: c.id, name: c.name, input });
        }
        let stop_reason = match self.finish_reason.as_deref() {
            Some("tool_calls") | Some("function_call") => StopReason::ToolUse,
            Some("length") => StopReason::MaxTokens,
            Some("content_filter") => StopReason::Refusal,
            _ if has_calls => StopReason::ToolUse,
            _ => StopReason::EndTurn,
        };
        Ok(ModelResponse { request_id: self.id, content, stop_reason, usage: self.usage })
    }
}

impl Provider for OpenAiProvider {
    fn complete<'a>(&'a self, req: &'a ModelRequest, on_delta: &'a mut (dyn FnMut(Delta) + Send)) -> BoxFut<'a, Result<ModelResponse, LlmFailure>> {
        Box::pin(self.run(req, on_delta))
    }
}
