//! Context packs, manifests, repository maps, and the per-thread ledger.
//!
//! The public entry point is [`ContextEngine`]. It compiles a bounded prompt
//! with a reusable stable prefix and a task-specific suffix, then stores the
//! result so the workbench can explain exactly what the agent saw.

pub mod ledger;
pub mod manifest;
pub mod pack;
pub mod repo_map;
pub mod retriever_spi;

pub use ledger::{ContextLedger, ContextStore, LedgerEntry};
pub use manifest::{
    compute_context_hash, hash_text, normalize_line_endings, ContextExclusion, ContextManifest,
    ManifestFile, ManifestSection, ManifestSkill, OmittedEntry, TruncatedEntry, TruncationMetadata,
};
pub use pack::{
    AttachedSkill, CompileRequest, ContextEngine, ContextPack, ContextReuse, ContextSection,
    ContextSettings,
};
pub use repo_map::{is_allowed, RepoMap};
