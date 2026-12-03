//! ServerError: the JSON error type every handler returns (moved verbatim from lib.rs in M4b; pure move).
#![allow(unused_imports)]

use crate::*;

#[derive(Debug)]
pub(crate) struct ServerError {
    pub(crate) message: String,
    pub(crate) status: StatusCode,
}

impl ServerError {
    pub(crate) fn bad(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: StatusCode::BAD_REQUEST }
    }
    pub(crate) fn internal(message: impl Into<String>) -> Self {
        Self { message: message.into(), status: StatusCode::INTERNAL_SERVER_ERROR }
    }
}

impl IntoResponse for ServerError {
    fn into_response(self) -> Response {
        (self.status, Json(serde_json::json!({"error": self.message}))).into_response()
    }
}
