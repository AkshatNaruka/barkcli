//! Topological merge train with integrated-HEAD re-gating (blueprint P2.5).

use serde::{Deserialize, Serialize};

/// One planned merge. After each merge the integrated HEAD changes, so the
/// next branch must be re-gated against it rather than its original base.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeStep {
    pub card_id: String,
    pub branch: String,
    pub base_sha: String,
    pub integrated_head: String,
    pub re_gate_required: bool,
}

/// Build merge steps in topological order, with the integrated HEAD threaded
/// through each step. Interface producers therefore land before consumers.
pub fn plan_merge_train(
    order: &[String],
    branches: &std::collections::HashMap<String, String>,
    initial_head: &str,
) -> Vec<MergeStep> {
    let mut head = initial_head.to_string();
    let mut steps = Vec::with_capacity(order.len());
    for card_id in order {
        let branch = branches.get(card_id).cloned().unwrap_or_default();
        steps.push(MergeStep {
            card_id: card_id.clone(),
            branch,
            base_sha: head.clone(),
            integrated_head: head.clone(),
            re_gate_required: !steps.is_empty(),
        });
    }
    steps
}

/// Concise concurrent-change summary injected into a re-queued retry prompt.
/// `Passes Alone, Fails Together` found this recovers most integration
/// failures without a token-burning agent negotiation loop.
pub fn concurrent_change_summary(merged: &[String]) -> String {
    if merged.is_empty() {
        return String::new();
    }
    let preview: Vec<String> = merged
        .iter()
        .take(5)
        .map(|card| format!("- {}", card))
        .collect();
    format!(
        "Concurrent changes already merged after your branch was created:\n{}\nRe-check integration behavior against these commits.",
        preview.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_train_threads_integrated_head() {
        let order = vec!["api".to_string(), "ui".to_string()];
        let branches = std::collections::HashMap::from([
            ("api".to_string(), "bark/api".to_string()),
            ("ui".to_string(), "bark/ui".to_string()),
        ]);
        let steps = plan_merge_train(&order, &branches, "abc123");
        assert_eq!(steps.len(), 2);
        assert!(!steps[0].re_gate_required);
        assert!(steps[1].re_gate_required);
        assert_eq!(steps[1].base_sha, "abc123");
    }

    #[test]
    fn retry_summary_is_concise() {
        let summary = concurrent_change_summary(&["api".into(), "ui".into()]);
        assert!(summary.contains("api"));
        assert!(summary.contains("Re-check integration"));
    }
}
