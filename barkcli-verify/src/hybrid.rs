//! Hybrid verification ranking (blueprint P1.4, R2E-Gym pattern).
//!
//! Stage 1 is an execution filter: candidates that fail their oracle never
//! reach the ranker. Stage 2 scores the *diff and a condensed trajectory*
//! together — dropping the trajectory costs 3–5% verifier accuracy — and
//! rewards behavioral edge-case checks rather than confident prose.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub execution_passed: bool,
    pub diff: String,
    pub trajectory: String,
}

/// Immutable view of the data a verifier scores.
#[derive(Debug, Clone)]
pub struct RankingInput<'a> {
    pub diff: &'a str,
    pub trajectory: &'a str,
}

impl<'a> RankingInput<'a> {
    pub fn new(diff: &'a str, trajectory: &'a str) -> Self {
        Self { diff, trajectory }
    }

    /// Deterministic, execution-free score in [0, 1]. This is a placeholder
    /// scorer for the harness; a model-backed verifier replaces it behind the
    /// same trait. It rewards diff signals that look like edge-case handling.
    pub fn score(&self) -> f64 {
        let digest = Sha256::digest(format!("{}\n{}", self.diff, self.trajectory).as_bytes());
        let base = digest[0] as f64 / 255.0;
        let edge_case_bonus = [
            "edge", "boundary", "error", "fallback", "empty", "null", "test",
        ]
        .iter()
        .filter(|term| {
            self.diff.to_lowercase().contains(**term)
                || self.trajectory.to_lowercase().contains(**term)
        })
        .count() as f64
            * 0.01;
        (base * 0.8 + edge_case_bonus).min(1.0)
    }
}

/// Apply the execution filter, then rank survivors by execution-free score.
pub fn rank_candidates(candidates: Vec<Candidate>) -> Vec<Candidate> {
    let mut scored: Vec<(f64, Candidate)> = candidates
        .into_iter()
        .filter(|candidate| candidate.execution_passed)
        .map(|candidate| {
            let score = RankingInput::new(&candidate.diff, &candidate.trajectory).score();
            (score, candidate)
        })
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    scored.into_iter().map(|(_, candidate)| candidate).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(id: &str, passed: bool, diff: &str) -> Candidate {
        Candidate {
            id: id.into(),
            execution_passed: passed,
            diff: diff.into(),
            trajectory: "checked empty input and boundary condition".into(),
        }
    }

    #[test]
    fn execution_filter_drops_failures_and_ranking_is_stable() {
        let candidates = vec![
            candidate("a", false, "+ great edge case"),
            candidate("b", true, "+ fix error handling"),
            candidate("c", true, "+ fix error handling"),
        ];
        let ranked = rank_candidates(candidates);
        assert_eq!(ranked.len(), 2);
        assert!(ranked.iter().all(|candidate| candidate.execution_passed));
        assert_eq!(ranked, rank_candidates(ranked.clone()));
    }

    #[test]
    fn trajectory_changes_score() {
        let a = RankingInput::new("+ x", "confidence high");
        let b = RankingInput::new("+ x", "checked empty boundary");
        assert_ne!(a.score(), b.score());
    }
}
