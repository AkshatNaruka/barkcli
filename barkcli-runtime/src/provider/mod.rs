//! Model providers. Each makes exactly one attempt; retries belong to the
//! kernel `RetryPolicy` (spec §3.6).

pub mod anthropic;
pub mod openai;
pub mod sse;

use barkcli_kernel::retry::LlmFailure;
use barkcli_kernel::tool::BoxFut;

use crate::model::{ModelRequest, ModelResponse};

/// Ephemeral streaming deltas (never logged — evidence K4).
#[derive(Debug, Clone, PartialEq)]
pub enum Delta {
    Text(String),
    Thinking(String),
    ToolInput { index: usize, partial: String },
}

pub trait Provider: Send + Sync {
    fn complete<'a>(
        &'a self,
        req: &'a ModelRequest,
        on_delta: &'a mut (dyn FnMut(Delta) + Send),
    ) -> BoxFut<'a, Result<ModelResponse, LlmFailure>>;
}

/// Build a single-attempt HTTP client backed by `rustls`'s `ring` provider so
/// the workspace links one TLS crypto backend instead of both `ring` and
/// `aws-lc-rs`.
pub(crate) fn http_client() -> reqwest::Client {
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}
