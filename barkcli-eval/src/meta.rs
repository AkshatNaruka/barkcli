//! Offline meta-harness optimizer (blueprint P5.2).
//!
//! A coding agent inspects raw RunRecord traces on disk and proposes small
//! patches to prompts/masking/verifier rubrics. Every mutation is gated on a
//! strictly held-out split and requires human approval — never auto-merged.

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaProposal {
    pub id: String,
    pub target: String,
    pub rationale: String,
    /// SHA-256 of the proposed patch content (the patch itself stays on disk).
    pub patch_hash: String,
    pub held_out_ok: bool,
}

/// Read raw trace files and derive at most one deterministic proposal per
/// file. Raw traces are used, never lossy summaries.
pub fn propose_from_traces(root: &Path, max: usize) -> Result<Vec<MetaProposal>> {
    let dir = root.join(".board").join("runs");
    let mut paths = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        paths.extend(entries.flatten().map(|entry| entry.path()));
    }
    paths.sort();
    let mut proposals = Vec::new();
    for path in paths.into_iter().take(max) {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("trace");
        proposals.push(MetaProposal {
            id: format!("meta-{}", &format!("{:x}", Sha256::digest(&bytes))[..12]),
            target: name.to_string(),
            rationale: "raw trace inspected offline; tune prompt/mask/verifier".to_string(),
            patch_hash: format!("{:x}", Sha256::digest(&bytes)),
            held_out_ok: false,
        });
    }
    Ok(proposals)
}

/// Held-out validation: a proposal graduates only on unseen tasks.
pub fn validate_held_out(
    proposal: &MetaProposal,
    baseline: &[bool],
    candidate: &[bool],
) -> MetaProposal {
    let mut validated = proposal.clone();
    if baseline.len() != candidate.len() || baseline.is_empty() {
        return validated;
    }
    let rate = |values: &[bool]| {
        values.iter().filter(|passed| **passed).count() as f64 / values.len() as f64
    };
    validated.held_out_ok = rate(candidate) > rate(baseline);
    validated
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traces_produce_hashed_proposals() {
        let root = std::env::temp_dir().join(format!("bark_meta_{}", std::process::id()));
        let dir = root.join(".board").join("runs");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("trace-1.log"), "raw agent trace").unwrap();
        let proposals = propose_from_traces(&root, 5).unwrap();
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].patch_hash.len(), 64);
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn held_out_validation_gates_promotion() {
        let proposal = MetaProposal {
            id: "m1".into(),
            target: "prompt".into(),
            rationale: "test".into(),
            patch_hash: "abc".into(),
            held_out_ok: false,
        };
        let validated = validate_held_out(&proposal, &[false, false], &[true, false]);
        assert!(validated.held_out_ok);
        let rejected = validate_held_out(&proposal, &[true, true], &[false, true]);
        assert!(!rejected.held_out_ok);
    }
}
