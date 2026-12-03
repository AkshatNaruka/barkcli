//! Retrieve output the pipeline saved to disk (evidence K14).

use std::sync::Arc;

use serde_json::{json, Value};

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::spill::Spill;
use barkcli_kernel::tool::{BoxFut, Tool};

use super::fs::window;
use super::NativeTool;
use crate::model::ToolSpec;

pub struct FetchSpillTool {
    spill: Arc<Spill>,
}

impl FetchSpillTool {
    pub fn new(spill: Arc<Spill>) -> Self {
        Self { spill }
    }
}

impl Tool for FetchSpillTool {
    fn name(&self) -> &str {
        "fetch_spill"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let locator = args["locator"].as_str().ok_or("`locator` must be a string")?;
            let text = self.spill.read(locator).map_err(|e| format!("cannot read spilled output '{locator}': {e}"))?;
            let offset = args["offset"].as_u64().unwrap_or(1) as usize;
            let limit = args["limit"].as_u64().unwrap_or(200) as usize;
            Ok(window(&text, offset, limit, locator))
        })
    }
}

impl NativeTool for FetchSpillTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "fetch_spill".into(),
            description: "Read a window of a tool output that was too large to show inline, by the locator given in the truncation notice.".into(),
            input_schema: json!({"type":"object","properties":{
                "locator":{"type":"string"},"offset":{"type":"integer","minimum":1},"limit":{"type":"integer","minimum":1}
            },"required":["locator"]}),
        }
    }
}
