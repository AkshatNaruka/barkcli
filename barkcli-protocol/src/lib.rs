//! Phase 2 universal protocol interoperability (blueprint P2.1).
//!
//! Agent Client Protocol reduces N×M editor/agent integrations to N+M. This
//! crate implements the typed wire surface used by barkcli both as an ACP
//! *client* (driving BYOS agents) and as an ACP *server* (T3 Code, Zed,
//! JetBrains). The transport is JSON-RPC 2.0 over stdio; the SDK boundary is
//! the [`AgentRuntime`] trait so an upstream Rust SDK can replace the local
//! implementation without changing callers.

pub mod acp;
pub mod cli;

pub use acp::{
    AgentRuntime, BarkAcpServer, Elicitation, JsonRpcRequest, JsonRpcResponse, SessionUpdate,
    PROTOCOL_VERSION,
};
