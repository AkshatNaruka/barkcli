//! Phase 0 evaluation foundation (blueprint P0.2–P0.4).
//!
//! Nothing here runs a live agent by default: the frozen suite is replayed
//! deterministically from fixtures so CI can compare harness configurations
//! without network access, sleeps, or polling. Live execution is opt-in via
//! `BARK_EVAL_LIVE=1` and is intentionally kept out of the default path.

pub mod ablation;
pub mod export;
pub mod optimize;
pub mod refine;
pub mod cli;
pub mod metrics;
pub mod meta;
pub mod race;
pub mod runner;
pub mod suite;
pub mod tamper;

pub use ablation::{AblationMatrix, ContextMode, McpProfile};
pub use export::{export_run, ExportRecord, MessageNode};
pub use optimize::{append_results, ratchet, OptimizeIteration};
pub use refine::{skill_candidate, snapshot, HarnessSnapshot, SkillCandidate};
pub use metrics::{AggregatedMetrics, SeedMetrics};
pub use meta::{MetaProposal, validate_held_out};
pub use race::{race, RaceAttempt, RaceResult};
pub use runner::{EvalConfig, EvalReport, SeedResult};
pub use suite::{load_suite, FrozenTask};
pub use tamper::{load_traps, TamperTrap};
