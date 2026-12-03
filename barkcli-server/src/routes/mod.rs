//! HTTP route handlers, one module per domain. The router itself is
//! assembled in lib.rs (`run_with_shutdown`).

pub(crate) mod agents;
pub(crate) mod boards;
pub(crate) mod bundles;
pub(crate) mod chat;
pub(crate) mod checkpoints;
pub(crate) mod git;
pub(crate) mod memory;
pub(crate) mod models;
pub(crate) mod orchestration;
pub(crate) mod project;
pub(crate) mod review;
pub(crate) mod runs;
pub(crate) mod specs;
pub(crate) mod tasks;
pub(crate) mod threads;
pub(crate) mod usage;
pub(crate) mod voice;
