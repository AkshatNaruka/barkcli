//! Research-backed planning for the web thread "Plan" mode.
//!
//! The old offline planner split every request into "slice 1" and "tests".
//! This module builds a read-only research prompt for the selected local
//! agent, parses its structured answer, and turns it into the same
//! `PlanProposal` the approval gate already understands.

use anyhow::{anyhow, Result};
use chrono::Utc;
use serde::{Deserialize, Serialize};

use super::autopilot::{PlanProposal, ProposalChild, ProposalRequirement};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ResearchStep {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub acceptance: Vec<String>,
    #[serde(default)]
    pub effort: u32,
    #[serde(default, alias = "priority")]
    pub priority: String,
    #[serde(default)]
    pub test_command: String,
    #[serde(default)]
    pub target_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ResearchPlan {
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub research: Vec<String>,
    #[serde(default, alias = "tasks")]
    pub steps: Vec<ResearchStep>,
    #[serde(default)]
    pub risks: Vec<String>,
    #[serde(default)]
    pub target_files: Vec<String>,
}

/// The planner runs read-only in the checkout. It must research before it
/// proposes, and it must return machine-readable JSON so the UI can render a
/// real plan instead of a generic split.
pub fn planning_prompt(
    request: &str,
    card_title: &str,
    skill: Option<&str>,
    output_path: Option<&str>,
) -> String {
    let mut out = String::new();
    out.push_str("You are Bark's planning agent. Produce a research-backed implementation plan.\n");
    out.push_str("RULES\n");
    out.push_str("- Read-only: do NOT edit, create, or delete any project file. Use your search/read tools.\n");
    if let Some(path) = output_path.filter(|p| !p.trim().is_empty()) {
        out.push_str(&format!(
            "- The ONLY file you may write is `{}`: write exactly the JSON object there. This is how Bark receives the plan; do not print it instead.\n",
            path
        ));
    }
    out.push_str("- Research the repository first: find the files, tests, commands, and conventions that this request actually touches. Cite what you find in `research`.\n");
    out.push_str("- Do not invent a generic 'slice 1 + tests' split. Derive atomic steps from the request and the code you inspected.\n");
    out.push_str("- 2-6 steps, each independently implementable, with concrete acceptance criteria and a real gate command when the repo has one.\n");
    out.push_str("- Do not ask the user questions. Return the JSON even if some detail is uncertain; put uncertainty in `risks`.\n");
    if let Some(skill) = skill.filter(|s| !s.trim().is_empty()) {
        out.push_str("\nPLANNING SKILL\n");
        out.push_str(skill.trim());
        out.push('\n');
    }
    out.push_str("\nOUTPUT FORMAT\n");
    out.push_str("Return ONLY one JSON object, no prose and no markdown fence:\n");
    out.push_str("{\"summary\":\"2-3 sentences\",\"research\":[\"path: what you learned\"],");
    out.push_str("\"steps\":[{\"title\":\"...\",\"detail\":\"...\",\"acceptance\":[\"...\"],");
    out.push_str("\"effort\":2,\"priority\":\"medium\",\"test_command\":\"...\",\"target_files\":[\"...\"]}],");
    out.push_str("\"risks\":[\"...\"],\"target_files\":[\"...\"]}\n");
    out.push_str("\nCARD TITLE\n");
    out.push_str(card_title);
    out.push_str("\n\nREQUEST\n");
    out.push_str(request.trim());
    out.push('\n');
    out
}

/// Extract a JSON object even when the agent wraps it in a markdown fence or
/// adds a sentence before/after it.
fn extract_json(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, ch) in text[start..].char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..start + offset + 1]);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parse a planner response. Falls back to a bulleted/plain-text list of steps
/// when the agent ignores the JSON contract, so Plan mode still produces a
/// useful plan rather than nothing.
pub fn parse_response(text: &str) -> Result<ResearchPlan> {
    if let Some(raw) = extract_json(text) {
        if let Ok(plan) = serde_json::from_str::<ResearchPlan>(raw) {
            if !plan.steps.is_empty() {
                return Ok(plan);
            }
        }
    }

    let mut plan = ResearchPlan::default();
    for line in text.lines() {
        let trimmed = line.trim().trim_start_matches('-').trim();
        let step = trimmed
            .splitn(2, '.')
            .collect::<Vec<_>>();
        let candidate = if step.len() == 2 && step[0].trim().parse::<u32>().is_ok() {
            step[1].trim()
        } else {
            trimmed
        };
        if candidate.is_empty() || candidate.starts_with('{') || candidate.starts_with('#') {
            continue;
        }
        if candidate.len() < 5 || candidate.len() > 160 {
            continue;
        }
        plan.steps.push(ResearchStep {
            title: candidate.chars().take(80).collect(),
            detail: candidate.to_string(),
            effort: 1,
            priority: "medium".into(),
            ..Default::default()
        });
        if plan.steps.len() >= 6 {
            break;
        }
    }
    if plan.steps.is_empty() {
        return Err(anyhow!("planner returned no usable steps"));
    }
    plan.summary = text.trim().chars().take(300).collect();
    Ok(plan)
}

/// Convert a research plan into the existing proposal shape so the approval
/// gate, Request Changes, and autopilot state need no changes.
pub fn into_proposal(
    plan: ResearchPlan,
    card_id: &str,
    card_title: &str,
    proposed_by: &str,
) -> PlanProposal {
    let mut requirements = Vec::new();
    let mut children = Vec::new();
    let mut total_effort = 0u32;

    for (index, step) in plan.steps.iter().enumerate() {
        let mut labels = vec!["plan:agent".to_string()];
        labels.extend(step.target_files.iter().take(3).map(|f| format!("file:{f}")));
        let mut acceptance = step.acceptance.clone();
        if !step.test_command.trim().is_empty() {
            acceptance.push(format!("Gate passes: {}", step.test_command.trim()));
        }
        if acceptance.is_empty() {
            acceptance.push(format!("Step {} is implemented and verified", index + 1));
        }
        total_effort += step.effort;
        requirements.push(ProposalRequirement {
            title: step.title.clone(),
            acceptance_criteria: acceptance.clone(),
            effort: step.effort,
        });
        children.push(ProposalChild {
            title: step.title.clone(),
            description: step.detail.clone(),
            priority: if step.priority.trim().is_empty() {
                "medium".to_string()
            } else {
                step.priority.clone()
            },
            effort: step.effort,
            labels,
            acceptance_criteria: acceptance,
        });
    }

    let risk_level = if plan.risks.len() > 2 {
        "high"
    } else if plan.risks.is_empty() {
        "low"
    } else {
        "medium"
    }
    .to_string();

    PlanProposal {
        card_id: card_id.to_string(),
        card_title: card_title.to_string(),
        proposed_at: Utc::now(),
        proposed_by: proposed_by.to_string(),
        requirements,
        children,
        estimated_total_effort: total_effort,
        risk_level,
        rationale: plan.summary.clone(),
        summary: Some(plan.summary),
        research: plan.research,
        risks: plan.risks,
        target_files: plan.target_files,
    }
}

/// Build the implementation prompt used when the user clicks Approve and Run.
/// This is what makes "proceed" execute the plan the user actually approved.
pub fn prompt_from_proposal(data: &serde_json::Value) -> Option<String> {
    let steps = data.get("children")?.as_array()?;
    if steps.is_empty() {
        return None;
    }
    let mut out = String::from(
        "Implement the approved plan in order. Keep each step scoped, run its gate, and commit the verified result. Do not merge.\n\n",
    );
    if let Some(summary) = data.get("summary").and_then(|v| v.as_str()) {
        if !summary.trim().is_empty() {
            out.push_str("Plan summary: ");
            out.push_str(summary.trim());
            out.push_str("\n\n");
        }
    }
    for (index, step) in steps.iter().enumerate() {
        out.push_str(&format!("{}. {}\n", index + 1, step.get("title").and_then(|v| v.as_str()).unwrap_or("Step")));
        if let Some(detail) = step.get("description").and_then(|v| v.as_str()) {
            if !detail.trim().is_empty() {
                out.push_str(&format!("   {}\n", detail.trim()));
            }
        }
        if let Some(ac) = step.get("acceptance_criteria").and_then(|v| v.as_array()) {
            for item in ac.iter().filter_map(|v| v.as_str()) {
                out.push_str(&format!("   - {}\n", item));
            }
        }
        out.push('\n');
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_fenced_json_plan() {
        let text = r#"Here is the plan:
```json
{"summary":"Add the route and cover it","research":["src/main.rs: server entry"],"steps":[{"title":"Add route","detail":"Add GET /ping","acceptance":["returns 200"],"effort":2,"priority":"high","test_command":"cargo test --quiet","target_files":["src/main.rs"]}],"risks":[],"target_files":["src/main.rs"]}
```
"#;
        let plan = parse_response(text).unwrap();
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].title, "Add route");
        assert_eq!(plan.research.len(), 1);
        let proposal = into_proposal(plan, "c", "T", "agent");
        assert_eq!(proposal.children.len(), 1);
        assert!(proposal.rationale.contains("Add the route"));
        assert!(proposal.children[0].acceptance_criteria.iter().any(|a| a.contains("cargo test")));
    }

    #[test]
    fn prompt_demands_research_and_carries_the_planning_skill() {
        let prompt = planning_prompt(
            "Add a ping route",
            "Ping",
            Some("- EARS requirements"),
            Some(".board/plans/ping.json"),
        );
        assert!(prompt.contains("Research the repository first"));
        assert!(prompt.contains("do NOT edit"));
        assert!(prompt.contains(".board/plans/ping.json"));
        assert!(prompt.contains("Return ONLY one JSON object"));
        assert!(prompt.contains("EARS requirements"));
        assert!(prompt.contains("Add a ping route"));
        assert!(!prompt.contains("Asking the user"));
    }

    #[test]
    fn falls_back_to_bulleted_steps() {
        let plan = parse_response("- Add the healthcheck route\n- Add tests for the route").unwrap();
        assert_eq!(plan.steps.len(), 2);
    }

    #[test]
    fn approval_prompt_uses_the_approved_steps() {
        let data = serde_json::json!({
            "summary": "Do the thing",
            "children": [{ "title": "First", "description": "Do first", "acceptance_criteria": ["it works"] }]
        });
        let prompt = prompt_from_proposal(&data).unwrap();
        assert!(prompt.contains("1. First"));
        assert!(prompt.contains("it works"));
        assert!(prompt.contains("Do the thing"));
    }
}
