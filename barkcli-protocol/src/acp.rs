//! Minimal ACP v1 JSON-RPC surface (blueprint P2.1).

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// ACP v1 protocol version. v2 is feature-flagged in the upstream SDK.
pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: Option<Value>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<Value>,
}

/// Typed progress streamed to IDE clients as `session/update` notifications.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionUpdate {
    Plan { steps: Vec<String> },
    AgentMessage { text: String },
    ToolCall { name: String },
    GateResult { passed: bool },
    Completed,
}

/// Structured elicitation (ACP `elicitation/create`, stabilised 2026-07).
/// Secrets are returned out-of-band and must never be placed in a transcript.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Elicitation {
    pub prompt: String,
    #[serde(default)]
    pub secret: bool,
}

/// Outbound BYOS runtime: an implementation adapts one agent CLI or ACP agent.
pub trait AgentRuntime: Send + Sync {
    fn name(&self) -> &str;
    fn prompt(&self, session_id: &str, text: &str) -> Result<Vec<SessionUpdate>>;
}

/// Inbound ACP server exposed by `barkcli acp`.
pub struct BarkAcpServer<R: AgentRuntime> {
    runtime: R,
    sessions: Vec<String>,
}

impl<R: AgentRuntime> BarkAcpServer<R> {
    pub fn new(runtime: R) -> Self {
        Self {
            runtime,
            sessions: Vec::new(),
        }
    }

    pub fn handle(&mut self, request: JsonRpcRequest) -> JsonRpcResponse {
        let result = match request.method.as_str() {
            "initialize" => Ok(json!({
                "protocolVersion": PROTOCOL_VERSION,
                "serverInfo": { "name": "barkcli", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "session": true, "elicitation": true }
            })),
            "session/new" => {
                let id = format!("session-{}", self.sessions.len() + 1);
                self.sessions.push(id.clone());
                Ok(json!({ "sessionId": id }))
            }
            "session/prompt" => {
                let session_id = request
                    .params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("session-1");
                let text = request
                    .params
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match self.runtime.prompt(session_id, text) {
                    Ok(updates) => Ok(json!({ "updates": updates })),
                    Err(error) => Err(json!({
                        "code": -32000,
                        "message": error.to_string()
                    })),
                }
            }
            "session/cancel" => Ok(json!({ "cancelled": true })),
            "elicitation/create" => {
                let prompt = request
                    .params
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let elicitation = Elicitation {
                    prompt: prompt.to_string(),
                    secret: request
                        .params
                        .get("secret")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                };
                // Secrets are acknowledged out-of-band; the transcript only
                // records that a value was requested, never the value itself.
                Ok(json!({
                    "action": "accept",
                    "prompt": elicitation.prompt,
                    "secret": elicitation.secret
                }))
            }
            other => Err(json!({ "code": -32601, "message": format!("method not found: {other}") })),
        };
        let (result_value, error_value) = match result {
            Ok(value) => (Some(value), None),
            Err(error) => (None, Some(error)),
        };
        JsonRpcResponse {
            jsonrpc: "2.0".into(),
            id: request.id,
            result: result_value,
            error: error_value,
        }
    }
}

/// Decode one JSON-RPC line from an ACP client.
pub fn decode_request(line: &str) -> Result<JsonRpcRequest> {
    let request: JsonRpcRequest = serde_json::from_str(line)?;
    if request.jsonrpc != "2.0" {
        return Err(anyhow!("invalid JSON-RPC version"));
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct EchoRuntime;
    impl AgentRuntime for EchoRuntime {
        fn name(&self) -> &str {
            "echo"
        }
        fn prompt(&self, _session: &str, text: &str) -> Result<Vec<SessionUpdate>> {
            Ok(vec![
                SessionUpdate::Plan {
                    steps: vec!["one".into()],
                },
                SessionUpdate::AgentMessage {
                    text: text.to_string(),
                },
                SessionUpdate::Completed,
            ])
        }
    }

    fn request(method: &str, params: Value) -> JsonRpcRequest {
        JsonRpcRequest {
            jsonrpc: "2.0".into(),
            id: Some(json!(1)),
            method: method.into(),
            params,
        }
    }

    #[test]
    fn initialize_and_prompt_stream_typed_updates() {
        let mut server = BarkAcpServer::new(EchoRuntime);
        let init = server.handle(request("initialize", json!({})));
        assert_eq!(init.result.unwrap()["protocolVersion"], PROTOCOL_VERSION);
        let new = server.handle(request("session/new", json!({})));
        let session = new.result.unwrap()["sessionId"].as_str().unwrap().to_string();
        let prompt = server.handle(request("session/prompt", json!({ "sessionId": session, "text": "hi" })));
        let updates = prompt.result.unwrap()["updates"].as_array().unwrap().clone();
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[2], json!(SessionUpdate::Completed));
    }

    #[test]
    fn elicitation_never_echoes_secret_values() {
        let mut server = BarkAcpServer::new(EchoRuntime);
        let response = server.handle(request(
            "elicitation/create",
            json!({ "prompt": "API key?", "secret": true }),
        ));
        let value = response.result.unwrap();
        assert_eq!(value["action"], "accept");
        assert!(value.get("value").is_none());
    }

    #[test]
    fn unknown_method_returns_jsonrpc_error() {
        let mut server = BarkAcpServer::new(EchoRuntime);
        let response = server.handle(request("nope", json!({})));
        assert!(response.error.is_some());
    }
}
