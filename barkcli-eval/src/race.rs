//! Conditional test-time scaling (blueprint P5.1).
//!
//! Spend extra rollouts only when the first attempt fails the gate. Winners
//! are ranked by the Phase 1 hybrid verifier, not by agent self-report.

use serde::{Deserialize, Serialize};

use barkcli_verify::{rank_candidates, Candidate};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceAttempt {
    pub id: String,
    pub execution_passed: bool,
    pub diff: String,
    pub trajectory: String,
    pub usd_cost: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RaceResult {
    pub winner: Option<String>,
    pub attempts_used: usize,
    pub total_cost_usd: f64,
    pub escalated: bool,
}

/// Run attempts in order. `on_fail_only` stops after a passing first attempt;
/// otherwise all `budget` attempts are ranked.
pub fn race(attempts: Vec<RaceAttempt>, on_fail_only: bool, budget: usize) -> RaceResult {
    let cap = budget.max(1);
    let mut used = Vec::new();
    let mut total_cost = 0.0;
    for attempt in attempts.into_iter().take(cap) {
        total_cost += attempt.usd_cost;
        let passed = attempt.execution_passed;
        used.push(attempt);
        if on_fail_only && passed {
            break;
        }
    }
    let candidates = used
        .iter()
        .map(|attempt| Candidate {
            id: attempt.id.clone(),
            execution_passed: attempt.execution_passed,
            diff: attempt.diff.clone(),
            trajectory: attempt.trajectory.clone(),
        })
        .collect();
    let winner = rank_candidates(candidates)
        .into_iter()
        .next()
        .map(|candidate| candidate.id);
    RaceResult {
        winner,
        attempts_used: used.len(),
        total_cost_usd: total_cost,
        escalated: used.len() > 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attempt(id: &str, passed: bool, cost: f64) -> RaceAttempt {
        RaceAttempt {
            id: id.into(),
            execution_passed: passed,
            diff: "+ fix boundary".into(),
            trajectory: "checked empty input".into(),
            usd_cost: cost,
        }
    }

    #[test]
    fn on_fail_only_stops_after_first_success() {
        let attempts = vec![attempt("a", true, 0.1), attempt("b", true, 0.2)];
        let result = race(attempts, true, 3);
        assert_eq!(result.winner, Some("a".to_string()));
        assert_eq!(result.attempts_used, 1);
        assert!(!result.escalated);
    }

    #[test]
    fn failure_escalates_within_budget() {
        let attempts = vec![
            attempt("a", false, 0.1),
            attempt("b", true, 0.2),
            attempt("c", true, 0.3),
        ];
        let result = race(attempts, true, 2);
        assert_eq!(result.attempts_used, 2);
        assert!(result.escalated);
        assert_eq!(result.winner, Some("b".to_string()));
        assert!((result.total_cost_usd - 0.3).abs() < 1e-9);
    }
}
