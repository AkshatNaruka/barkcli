//! Phase 2 deterministic multi-agent coordination (blueprint P2.2–P2.5).

pub mod claim;
pub mod cli;
pub mod dag;
pub mod merge;
pub mod ownership;

pub use claim::{Claim, ClaimRegistry};
pub use dag::{DAGPlan, TaskNode};
pub use merge::{concurrent_change_summary, plan_merge_train, MergeStep};
pub use ownership::{extract_symbols, verify_ownership};
