//! Phase 3 context engineering and static code intelligence.

pub mod cli;
pub mod graph;
pub mod initializer;
pub mod observe;

pub use graph::{CodeGraph, GraphEdge, GraphEntity};
pub use observe::{Observation, ObservationMasker};
