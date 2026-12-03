//! Anthropic Messages streaming client. DeepSeek serves the same protocol at
//! `https://api.deepseek.com/anthropic` (evidence §6). DeepSeek-specific
//! parameters are isolated in `Dialect` — they are UNVERIFIED against the
//! official docs (proxy-blocked during research).

use futures_util::StreamExt;
use serde_json::{json, Value};

use barkcli_kernel::retry::{FailureCode, LlmFailure};
use barkcli_kernel::tool::BoxFut;

use super::sse::SseParser;
use super::{Delta, Provider};
use crate::model::{ContentBlock, Effort, ModelRequest, ModelResponse, StopReason, Usage};

const ANTHROPIC_VERSION: &str = "2023-06-01";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    /// Extended thinking via `thinking.budget_tokens`.
    Anthropic,
    /// Effort via `output_config.effort`; Off via `thinking.type = disabled`.
    DeepSeek,
}

pub struct AnthropicProvider {
    base_url: String,
    api_key: String,
    dialect: Dialect,
    http: reqwest::Client,
}

fn failure(code: FailureCode, status: Option<u16>, message: impl Into<String>) -> LlmFailure {
    LlmFailure { code, status, retry_after_ms: None, request_id: None, message: message.into() }
}

impl AnthropicProvider {
    pub fn new(base_url: String, api_key: String, dialect: Dialect) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            dialect,
            // No client-level retries: one attempt per call (K12).
            http: reqwest::Client::builder().build().unwrap_or_else(|_| reqwest::Client::new()),
        }
    }

    pub fn body(&self, req: &ModelRequest) -> Value {
        let mut body = json!({
            "model": req.model,
            "max_tokens": req.max_tokens,
            "stream": true,
            "messages": req.messages,
        });
        if !req.system.is_empty() {
            body["system"] = json!([{ "type": "text", "text": req.system }]);
        }
        if !req.tools.is_empty() {
            body["tools"] = json!(req.tools);
            if !req.allow_tools {
                body["tool_choice"] = json!({ "type": "none" });
            }
        }
        if self.dialect == Dialect::Anthropic {
            // Explicit breakpoints: tools+system prefix, and a moving one on the
            // last message (DeepSeek caches prefixes automatically).
            if let Some(sys) = body["system"].get_mut(0) {
                sys["cache_control"] = json!({ "type": "ephemeral" });
            }
            if let Some(last) = body["messages"].as_array_mut().and_then(|m| m.last_mut()) {
                if let Some(block) = last["content"].as_array_mut().and_then(|c| c.last_mut()) {
                    if block["type"] != "thinking" {
                        block["cache_control"] = json!({ "type": "ephemeral" });
                    }
                }
            }
        }
        match (self.dialect, req.effort) {
            (_, Effort::Off) => body["thinking"] = json!({ "type": "disabled" }),
            (Dialect::DeepSeek, effort) => body["output_config"] = json!({ "effort": effort.as_str() }),
            (Dialect::Anthropic, effort) => {
                let want: u32 = match effort {
                    Effort::Low => 2_048,
                    Effort::High => 8_192,
                    _ => 32_000,
                };
                // budget_tokens must be ≥1024 and leave ≥4096 tokens for the
                // visible answer / tool call.
                let budget = want.min(req.max_tokens.saturating_sub(4_096)).max(1_024);
                body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
            }
        }
        body
    }

    async fn run(&self, req: &ModelRequest, on_delta: &mut (dyn FnMut(Delta) + Send)) -> Result<ModelResponse, LlmFailure> {
        let mut rb = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .header("content-type", "application/json");
        if self.dialect == Dialect::DeepSeek {
            rb = rb.bearer_auth(&self.api_key);
        }
        let resp = rb.json(&self.body(req)).send().await.map_err(|e| {
            let code = if e.is_timeout() { FailureCode::Timeout } else { FailureCode::Network };
            failure(code, None, e.to_string())
        })?;
        let status = resp.status().as_u16();
        let header_request_id = resp
            .headers()
            .get("request-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if !(200..300).contains(&status) {
            let retry_after_ms = resp
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<f64>().ok())
                .map(|secs| (secs * 1000.0) as u64);
            let text = resp.text().await.unwrap_or_default();
            let mut f = map_status(status, &text);
            f.retry_after_ms = retry_after_ms;
            f.request_id = header_request_id;
            return Err(f);
        }
        let mut acc = Accumulator { request_id: header_request_id, ..Accumulator::default() };
        let mut parser = SseParser::default();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| failure(FailureCode::Network, Some(status), e.to_string()))?;
            for ev in parser.push(&chunk) {
                acc.apply(&ev.event, &ev.data, on_delta)?;
                if acc.done {
                    return acc.finish();
                }
            }
        }
        Err(failure(FailureCode::Network, Some(status), "stream ended before message_stop"))
    }
}

pub(crate) fn map_status(status: u16, body: &str) -> LlmFailure {
    let message = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
        .unwrap_or_else(|| body.chars().take(500).collect());
    let lower = message.to_lowercase();
    let code = match status {
        429 => FailureCode::RateLimited,
        500 | 502 | 503 | 529 => FailureCode::Overloaded,
        408 | 504 => FailureCode::Timeout,
        401 | 403 => FailureCode::Auth,
        400 | 413 if lower.contains("too long") || lower.contains("context length") || lower.contains("context window") || lower.contains("maximum context") => {
            FailureCode::ContextOverflow
        }
        400 | 404 | 413 | 422 => FailureCode::InvalidRequest,
        _ => FailureCode::Other,
    };
    failure(code, Some(status), message)
}

#[derive(Debug)]
enum Partial {
    Text(String),
    Thinking { thinking: String, signature: String },
    ToolUse { id: String, name: String, json: String },
}

#[derive(Default)]
struct Accumulator {
    request_id: Option<String>,
    blocks: Vec<Option<Partial>>,
    stop_reason: Option<String>,
    usage: Usage,
    done: bool,
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

impl Accumulator {
    fn slot(&mut self, index: usize) -> &mut Option<Partial> {
        if self.blocks.len() <= index {
            self.blocks.resize_with(index + 1, || None);
        }
        &mut self.blocks[index]
    }

    fn read_usage(&mut self, usage: &Value) {
        if usage.is_null() {
            return;
        }
        if let Some(cached) = usage.get("cache_read_input_tokens").or_else(|| usage.get("prompt_cache_hit_tokens")) {
            self.usage.input_cached = u(cached);
        }
        if let Some(input) = usage.get("input_tokens") {
            self.usage.input_uncached = u(input) + u(&usage["cache_creation_input_tokens"]);
        }
        if let Some(miss) = usage.get("prompt_cache_miss_tokens") {
            self.usage.input_uncached = u(miss);
        }
        if let Some(out) = usage.get("output_tokens") {
            self.usage.output = u(out);
        }
    }

    fn apply(&mut self, event: &str, data: &str, on_delta: &mut (dyn FnMut(Delta) + Send)) -> Result<(), LlmFailure> {
        let v: Value = serde_json::from_str(data)
            .map_err(|e| failure(FailureCode::Other, None, format!("bad SSE json for {event}: {e}")))?;
        let index = v["index"].as_u64().unwrap_or(0) as usize;
        match event {
            "message_start" => {
                if self.request_id.is_none() {
                    self.request_id = v["message"]["id"].as_str().map(str::to_string);
                }
                self.read_usage(&v["message"]["usage"]);
            }
            "content_block_start" => {
                let cb = &v["content_block"];
                let partial = match cb["type"].as_str() {
                    Some("text") => Partial::Text(cb["text"].as_str().unwrap_or("").to_string()),
                    Some("thinking") => Partial::Thinking {
                        thinking: cb["thinking"].as_str().unwrap_or("").to_string(),
                        signature: cb["signature"].as_str().unwrap_or("").to_string(),
                    },
                    Some("tool_use") => Partial::ToolUse {
                        id: cb["id"].as_str().unwrap_or("").to_string(),
                        name: cb["name"].as_str().unwrap_or("").to_string(),
                        json: String::new(),
                    },
                    _ => return Ok(()),
                };
                *self.slot(index) = Some(partial);
            }
            "content_block_delta" => {
                let d = &v["delta"];
                match (d["type"].as_str(), self.slot(index)) {
                    (Some("text_delta"), Some(Partial::Text(t))) => {
                        let s = d["text"].as_str().unwrap_or("");
                        t.push_str(s);
                        on_delta(Delta::Text(s.to_string()));
                    }
                    (Some("thinking_delta"), Some(Partial::Thinking { thinking, .. })) => {
                        let s = d["thinking"].as_str().unwrap_or("");
                        thinking.push_str(s);
                        on_delta(Delta::Thinking(s.to_string()));
                    }
                    (Some("signature_delta"), Some(Partial::Thinking { signature, .. })) => {
                        signature.push_str(d["signature"].as_str().unwrap_or(""));
                    }
                    (Some("input_json_delta"), Some(Partial::ToolUse { json, .. })) => {
                        let s = d["partial_json"].as_str().unwrap_or("");
                        json.push_str(s);
                        on_delta(Delta::ToolInput { index, partial: s.to_string() });
                    }
                    _ => {}
                }
            }
            "message_delta" => {
                if let Some(r) = v["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(r.to_string());
                }
                self.read_usage(&v["usage"]);
            }
            "message_stop" => self.done = true,
            "error" => {
                let kind = v["error"]["type"].as_str().unwrap_or("");
                let code = match kind {
                    "overloaded_error" | "api_error" => FailureCode::Overloaded,
                    "rate_limit_error" => FailureCode::RateLimited,
                    "authentication_error" | "permission_error" => FailureCode::Auth,
                    "invalid_request_error" => FailureCode::InvalidRequest,
                    _ => FailureCode::Other,
                };
                return Err(failure(code, None, v["error"]["message"].as_str().unwrap_or(kind).to_string()));
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<ModelResponse, LlmFailure> {
        let content = self
            .blocks
            .into_iter()
            .flatten()
            .map(|p| match p {
                Partial::Text(text) => ContentBlock::Text { text },
                Partial::Thinking { thinking, signature } => ContentBlock::Thinking { thinking, signature },
                Partial::ToolUse { id, name, json } => {
                    let input = if json.trim().is_empty() {
                        json!({})
                    } else {
                        serde_json::from_str(&json).unwrap_or_else(|_| json!({ "__invalid_json": json }))
                    };
                    ContentBlock::ToolUse { id, name, input }
                }
            })
            .collect();
        Ok(ModelResponse {
            request_id: self.request_id,
            content,
            stop_reason: StopReason::parse(self.stop_reason.as_deref().unwrap_or("end_turn")),
            usage: self.usage,
        })
    }
}

impl Provider for AnthropicProvider {
    fn complete<'a>(
        &'a self,
        req: &'a ModelRequest,
        on_delta: &'a mut (dyn FnMut(Delta) + Send),
    ) -> BoxFut<'a, Result<ModelResponse, LlmFailure>> {
        Box::pin(self.run(req, on_delta))
    }
}
