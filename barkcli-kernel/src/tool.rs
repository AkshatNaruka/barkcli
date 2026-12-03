//! Tool contract shared by built-in, MCP and out-of-process tools.

use std::future::Future;
use std::pin::Pin;

use serde_json::Value;

use crate::cancel::CancelScope;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
}

pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    /// `Ok(content)` on success; `Err(message)` becomes a model-visible error result.
    /// Long-running tools should watch `scope` and stop promptly when cancelled.
    fn call<'a>(&'a self, args: &'a Value, scope: &'a CancelScope) -> BoxFut<'a, std::result::Result<String, String>>;
}
