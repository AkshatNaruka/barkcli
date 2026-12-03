//! Phase 2 deterministic multi-agent coordination (blueprint P2.2–P2.4).
//! The merge train lives in barkcli-core (`runtime::merge_train`); the unused
//! duplicate planner that lived here was removed in M4b.

pub mod claim;
pub mod cli;
pub mod dag;
pub mod ownership;

pub use claim::{Claim, ClaimRegistry};
pub use dag::{DAGPlan, TaskNode};
pub use ownership::{extract_symbols, verify_ownership};
