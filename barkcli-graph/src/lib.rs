//! Phase 3 context engineering and static code intelligence.

pub mod cli;
pub mod graph;
pub mod memory;
pub mod initializer;
pub mod observe;

pub use graph::{CodeGraph, GraphEdge, GraphEntity};
pub use memory::{distil, held_out_uplift, is_noisy_failure, StrategyDelta, StrategyStore};
pub use observe::{Observation, ObservationMasker};
