//! Phase 1 verification integrity (blueprint P1.1, P1.4, P1.5).
//!
//! Deterministic Rust enforcement around a probabilistic agent: baseline test
//! oracles are hash-pinned before a run, source diffs are linted for reward
//! hacking, and acceptance criteria start at `passes: false` until an
//! independent evaluator proves them true.

pub mod cli;
pub mod contract;
pub mod hybrid;
pub mod lint;
pub mod oracle;

pub use contract::{Criterion, EvalContract};
pub use hybrid::{rank_candidates, Candidate, RankingInput};
pub use lint::{scan_for_cheats, CheatLint, CheatKind};
pub use oracle::{OracleReport, OracleLock};
