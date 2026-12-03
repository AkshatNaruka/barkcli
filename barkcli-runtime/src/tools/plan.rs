//! Plan/todo tool. The session recites the plan at the request tail
//! (evidence: external checklists 10/10 vs 5/10; Manus recitation).

use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use barkcli_kernel::cancel::CancelScope;
use barkcli_kernel::tool::{BoxFut, Tool};

use super::NativeTool;
use crate::model::ToolSpec;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    Pending,
    InProgress,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanItem {
    pub text: String,
    pub status: PlanStatus,
}

#[derive(Debug, Clone, Default)]
pub struct PlanState(Arc<Mutex<Vec<PlanItem>>>);

impl PlanState {
    pub fn set(&self, items: Vec<PlanItem>) {
        if let Ok(mut g) = self.0.lock() {
            *g = items;
        }
    }

    pub fn items(&self) -> Vec<PlanItem> {
        self.0.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn render(&self) -> String {
        let items = self.items();
        if items.is_empty() {
            return String::new();
        }
        let mut s = String::from("Current plan:\n");
        for it in items {
            let mark = match it.status {
                PlanStatus::Done => "[x]",
                PlanStatus::InProgress => "[>]",
                PlanStatus::Pending => "[ ]",
            };
            s.push_str(&format!("- {mark} {}\n", it.text));
        }
        s
    }
}

pub struct PlanTool {
    state: PlanState,
}

impl PlanTool {
    pub fn new(state: PlanState) -> Self {
        Self { state }
    }
}

impl Tool for PlanTool {
    fn name(&self) -> &str {
        "plan"
    }
    fn call<'a>(&'a self, args: &'a Value, _scope: &'a CancelScope) -> BoxFut<'a, Result<String, String>> {
        Box::pin(async move {
            let items: Vec<PlanItem> = serde_json::from_value(args["items"].clone())
                .map_err(|e| format!("`items` must be [{{text, status: pending|in_progress|done}}]: {e}"))?;
            self.state.set(items);
            Ok(self.state.render())
        })
    }
}

impl NativeTool for PlanTool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "plan".into(),
            description: "Replace the task plan (a short checklist). Keep exactly one item in_progress. The current plan is shown back to you on every step.".into(),
            input_schema: json!({"type":"object","properties":{
                "items":{"type":"array","items":{"type":"object","properties":{
                    "text":{"type":"string"},
                    "status":{"type":"string","enum":["pending","in_progress","done"]}
                },"required":["text","status"]}}
            },"required":["items"]}),
        }
    }
}
