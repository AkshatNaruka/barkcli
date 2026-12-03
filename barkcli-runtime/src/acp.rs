//! ACP stdio server driving the native agent (spec §6.2).
//!
//! Newline-delimited JSON-RPC 2.0. Implements `initialize`, `session/new`,
//! `session/prompt` (ACP v1 `prompt` content blocks, or legacy `text`) with a
//! `session/update` notification carrying the agent's message, and
//! `session/cancel` (stops the running turn). Prompts run in background tasks
//! so input keeps being read; one prompt at a time per session. Field names
//! beyond these are UNVERIFIED against the full ACP v1 schema.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::Mutex;

use barkcli_kernel::cancel::{CancelCause, CancelScope};

use crate::cli::{run_agent_shared, AgentArgs, SharedLog};

pub const ACP_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, Default)]
pub struct AcpConfig {
    /// Template for every run (provider, model, sandbox, db...); cwd and task
    /// come from the ACP session and prompt.
    pub base: AgentArgs,
}

#[derive(Default)]
struct AcpSession {
    cwd: PathBuf,
    barkcli_session: Option<String>,
    /// Scope of the prompt currently running, if any.
    running: Option<CancelScope>,
}

type Sessions = Arc<Mutex<HashMap<String, AcpSession>>>;
type Writer<W> = Arc<Mutex<W>>;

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

async fn write<W: AsyncWrite + Unpin>(w: &Writer<W>, v: &Value) -> std::io::Result<()> {
    let mut w = w.lock().await;
    w.write_all(format!("{v}\n").as_bytes()).await?;
    w.flush().await
}

/// Run one prompt to completion (or cancellation) and send its update + result.
async fn run_prompt<W: AsyncWrite + Unpin + Send + 'static>(id: Value, sid: String, args: AgentArgs, scope: CancelScope, log: SharedLog, sessions: Sessions, writer: Writer<W>) {
    let result = run_agent_shared(args, scope, Some(log)).await;
    let reply = match result {
        Ok(summary) => {
            {
                let mut map = sessions.lock().await;
                if let Some(entry) = map.get_mut(&sid) {
                    entry.barkcli_session = Some(summary.session.clone());
                    entry.running = None;
                }
            }
            let update = json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "sessionId": sid, "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": summary.final_text }
                }}
            });
            let _ = write(&writer, &update).await;
            match stop_reason(&summary.reason) {
                Some(r) => response(&id, json!({ "stopReason": r })),
                None => error(&id, -32000, summary.reason),
            }
        }
        Err(e) => {
            if let Some(entry) = sessions.lock().await.get_mut(&sid) {
                entry.running = None;
            }
            error(&id, -32000, e)
        }
    };
    let _ = write(&writer, &reply).await;
}

pub async fn serve<R, W>(mut reader: R, writer: W, cfg: AcpConfig) -> std::io::Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let writer: Writer<W> = Arc::new(Mutex::new(writer));
    // One writer for the whole server: concurrent sessions share it.
    let db = cfg.base.db.clone().unwrap_or_else(crate::cli::default_db);
    let (log, log_thread) = SharedLog::open(db).await.map_err(std::io::Error::other)?;
    let sessions: Sessions = Arc::new(Mutex::new(HashMap::new()));
    let mut tasks = Vec::new();
    let mut counter = 0u64;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            // Input closed: let running prompts finish so their results are sent.
            for t in tasks {
                let _ = t.await;
            }
            drop(log);
            let _ = tokio::task::spawn_blocking(move || log_thread.join()).await;
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else {
            write(&writer, &error(&Value::Null, -32700, "parse error")).await?;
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
                    sessions.lock().await.insert(sid.clone(), AcpSession { cwd, ..Default::default() });
                    Some(response(&id, json!({ "sessionId": sid })))
                }
                _ => Some(error(&id, -32602, "session/new needs an absolute `cwd`")),
            },
            "session/prompt" => {
                let sid = params["sessionId"].as_str().unwrap_or("").to_string();
                let text = prompt_text(params);
                let mut map = sessions.lock().await;
                match (map.get_mut(&sid), text) {
                    (None, _) => Some(error(&id, -32602, format!("unknown session '{sid}'"))),
                    (_, None) => Some(error(&id, -32602, "session/prompt needs text content")),
                    (Some(s), Some(_)) if s.running.is_some() => Some(error(&id, -32000, "a prompt is already running in this session")),
                    (Some(s), Some(text)) => {
                        let scope = CancelScope::root();
                        s.running = Some(scope.clone());
                        let mut args = cfg.base.clone();
                        args.cwd = Some(s.cwd.clone());
                        args.task = text;
                        args.continue_session = s.barkcli_session.clone();
                        drop(map);
                        tasks.retain(|t: &tokio::task::JoinHandle<()>| !t.is_finished());
                        tasks.push(tokio::spawn(run_prompt(id.clone(), sid, args, scope, log.clone(), Arc::clone(&sessions), Arc::clone(&writer))));
                        None
                    }
                }
            }
            "session/cancel" => {
                let sid = params["sessionId"].as_str().unwrap_or("");
                if let Some(scope) = sessions.lock().await.get(sid).and_then(|s| s.running.clone()) {
                    // The prompt answers with stopReason "cancelled" once the turn has stopped.
                    scope.cancel(CancelCause::User);
                }
                if is_notification { None } else { Some(response(&id, Value::Null)) }
            }
            _ if is_notification => None,
            other => Some(error(&id, -32601, format!("method not found: {other}"))),
        };
        if let Some(r) = reply {
            write(&writer, &r).await?;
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
