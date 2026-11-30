//! Phase 1 pre-execution security (blueprint P1.3).
//!
//! Four deterministic layers, all in Rust: declarative policy, blocking
//! lifecycle hooks, an OS sandbox command builder (Seatbelt on macOS,
//! Landlock/seccomp-ready profile on Linux), and an optional Guardian hook
//! slot for ambiguous commands. Nothing here relies on prose rules in
//! AGENTS.md or CLAUDE.md.

pub mod cli;
pub mod hooks;
pub mod policy;
pub mod sandbox;

pub use hooks::{HookContext, HookEvent, HookResult, HookRunner};
pub use policy::{Decision, Policy};
pub use sandbox::{SandboxBackend, SandboxPlan};
