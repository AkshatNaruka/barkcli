//! ACP stdio server driving the native agent (spec §6.2).
//!
//! Newline-delimited JSON-RPC 2.0. Implements `initialize`, `session/new`,
//! `session/prompt` (ACP v1 `prompt` content blocks, or legacy `text`) with a
//! `session/update` notification carrying the agent's message, and
//! `session/cancel`. Field names beyond these are UNVERIFIED against the full
//! ACP v1 schema. Prompts are processed one at a time (v1 limitation).

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use crate::cli::{run_agent, AgentArgs};

pub const ACP_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct AcpConfig {
    /// Template for every run (provider, model, sandbox, db...); cwd and task
    /// come from the ACP session and prompt.
    pub base: AgentArgs,
}

struct AcpSession {
    cwd: PathBuf,
    barkcli_session: Option<String>,
}

fn response(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

fn prompt_text(params: &Value) -> Option<String> {
    if let Some(blocks) = params["prompt"].as_array() {
        let text: Vec<&str> = blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect();
        if !text.is_empty() {
            return Some(text.join("\n\n"));
        }
    }
    params["text"].as_str().map(str::to_string)
}

fn stop_reason(reason: &str) -> Option<&'static str> {
    match reason {
        "completed" => Some("end_turn"),
        "budget" | "max_tokens" => Some("max_tokens"),
        "aborted" | "interrupted" => Some("cancelled"),
        "blocked" => Some("refusal"),
        _ => None,
    }
}

async fn write<W: AsyncWrite + Unpin>(w: &mut W, v: &Value) -> std::io::Result<()> {
    w.write_all(format!("{v}\n").as_bytes()).await?;
    w.flush().await
}

pub async fn serve<R, W>(mut reader: R, mut writer: W, cfg: AcpConfig) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut sessions: HashMap<String, AcpSession> = HashMap::new();
    let mut counter = 0u64;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            write(&mut writer, &error(&Value::Null, -32700, "parse error")).await?;
            continue;
        };
        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let is_notification = req.get("id").is_none();
        let method = req["method"].as_str().unwrap_or("");
        let params = &req["params"];
        let reply = match method {
            "initialize" => Some(response(
                &id,
                json!({
                    "protocolVersion": ACP_PROTOCOL_VERSION,
                    "agentCapabilities": { "loadSession": false, "promptCapabilities": { "image": false, "audio": false, "embeddedContext": false } },
                    "authMethods": [],
                    "agentInfo": { "name": "barkcli", "version": env!("CARGO_PKG_VERSION") }
                }),
            )),
            "session/new" => match params["cwd"].as_str().map(PathBuf::from) {
                Some(cwd) if cwd.is_absolute() => {
                    counter += 1;
                    let sid = format!("acp-{counter}");
                    sessions.insert(sid.clone(), AcpSession { cwd, barkcli_session: None });
                    Some(response(&id, json!({ "sessionId": sid })))
                }
                _ => Some(error(&id, -32602, "session/new needs an absolute `cwd`")),
            },
            "session/prompt" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_string();
                match (sessions.get(&sid), prompt_text(params)) {
                    (None, _) => Some(error(&id, -32602, format!("unknown session '{sid}'"))),
                    (_, None) => Some(error(&id, -32602, "session/prompt needs text content")),
                    (Some(s), Some(text)) => {
                        let mut args = cfg.base.clone();
                        args.cwd = Some(s.cwd.clone());
                        args.task = text;
                        args.continue_session = s.barkcli_session.clone();
                        match run_agent(args).await {
                            Ok(summary) => {
                                if let Some(entry) = sessions.get_mut(&sid) {
                                    entry.barkcli_session = Some(summary.session.clone());
                                }
                                let update = json!({
                                    "jsonrpc": "2.0",
                                    "method": "session/update",
                                    "params": { "sessionId": sid, "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": summary.final_text }
                                    }}
                                });
                                write(&mut writer, &update).await?;
                                match stop_reason(&summary.reason) {
                                    Some(r) => Some(response(&id, json!({ "stopReason": r }))),
                                    None => Some(error(&id, -32000, summary.reason)),
                                }
                            }
                            Err(e) => Some(error(&id, -32000, e)),
                        }
                    }
                }
            }
            "session/cancel" => {
                // Prompts run to completion one at a time in v1; acknowledge only.
                if is_notification { None } else { Some(response(&id, Value::Null)) }
            }
            _ if is_notification => None,
            other => Some(error(&id, -32601, format!("method not found: {other}"))),
        };
        if let Some(r) = reply {
            write(&mut writer, &r).await?;
        }
    }
}

/// `barkcli acp` entry point: serve ACP on stdio. Returns the exit code.
pub fn main() -> i32 {
    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };
    let result = rt.block_on(serve(tokio::io::BufReader::new(tokio::io::stdin()), tokio::io::stdout(), AcpConfig::default()));
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("error: {e}");
            1
        }
    }
}
