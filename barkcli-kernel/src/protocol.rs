//! barkcli wire protocol v1 (spec §3.9, evidence K18). Defined once in Rust;
//! JSON Schema and TypeScript are generated and committed. Separate from
//! in-process kernel types on purpose.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const PROTOCOL_MAJOR: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct InitializeParams {
    pub client_name: String,
    pub protocol_major: u32,
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub experimental: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct InitializeResult {
    pub server_name: String,
    pub server_version: String,
    pub protocol_major: u32,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct Thread {
    pub id: String,
    pub title: String,
    #[ts(type = "number")]
    pub created_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum TurnStatus {
    Running,
    Completed,
    Aborted,
    Failed,
    Budget,
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct Turn {
    pub thread_id: String,
    pub turn: u32,
    pub status: TurnStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "type", rename_all = "snake_case")]
#[ts(export)]
pub enum Item {
    UserMessage { text: String },
    AssistantMessage { text: String },
    ToolCall { call_id: String, name: String, arguments: String },
    ToolResult { call_id: String, content: String, is_error: bool },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[ts(export)]
pub struct EventNotification {
    pub thread_id: String,
    #[ts(type = "number")]
    pub seq: u64,
    pub kind: String,
    #[ts(type = "unknown")]
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "message", content = "body", rename_all = "snake_case")]
#[ts(export)]
pub enum ProtocolV1 {
    Initialize(InitializeParams),
    Initialized(InitializeResult),
    Thread(Thread),
    Turn(Turn),
    Item(Item),
    Event(EventNotification),
}
