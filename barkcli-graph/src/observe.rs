//! Deterministic observation masking (blueprint P3.1).
//!
//! Raw tool output is ~84% of an agent turn and drives context rot. Keep the
//! reasoning/action history intact, but replace outputs older than a rolling
//! window M with compact on-disk pointers. No LLM summarisation by default.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub seq: usize,
    pub action: String,
    pub raw_output: String,
    #[serde(default)]
    pub pointer: Option<String>,
    #[serde(default)]
    pub masked: bool,
}

/// Mask observations older than `window` turns, offloading raw bytes to
/// `.board/runs/<run_id>/obs_<seq>.log`. Pure: pass an explicit root so tests
/// are deterministic and no clock is read.
pub struct ObservationMasker {
    pub window: usize,
}

impl Default for ObservationMasker {
    fn default() -> Self {
        Self { window: 8 }
    }
}

impl ObservationMasker {
    pub fn new(window: usize) -> Self {
        Self {
            window: window.max(1),
        }
    }

    /// `--obs-mask-window=N` / `BARK_OBS_WINDOW`. Expiry condition: retire
    /// masking if Phase 0 long-horizon tasks show no context-rot benefit.
    pub fn from_env() -> Self {
        let window = std::env::var("BARK_OBS_WINDOW")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(8);
        Self::new(window)
    }

    pub fn mask(&self, observations: &mut [Observation], root: &Path, run_id: &str) -> std::io::Result<()> {
        let cutoff = observations.len().saturating_sub(self.window);
        let dir = root.join(".board").join("runs").join(run_id);
        std::fs::create_dir_all(&dir)?;
        for observation in observations.iter_mut().take(cutoff) {
            if observation.masked {
                continue;
            }
            let filename = format!("obs_{}.log", observation.seq);
            std::fs::write(dir.join(&filename), &observation.raw_output)?;
            observation.pointer = Some(format!(".board/runs/{}/{}", run_id, filename));
            observation.raw_output.clear();
            observation.masked = true;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_only_observations_outside_the_window() {
        let root = std::env::temp_dir().join(format!("bark_obs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut observations: Vec<Observation> = (1..=10)
            .map(|seq| Observation {
                seq,
                action: format!("step-{seq}"),
                raw_output: format!("output-{seq}"),
                pointer: None,
                masked: false,
            })
            .collect();
        ObservationMasker::new(3).mask(&mut observations, &root, "run-1").unwrap();
        assert!(observations[..7].iter().all(|o| o.masked && o.pointer.is_some()));
        assert!(observations[7..].iter().all(|o| !o.masked));
        assert_eq!(
            std::fs::read_to_string(root.join(".board/runs/run-1/obs_1.log")).unwrap(),
            "output-1"
        );
        std::fs::remove_dir_all(root).ok();
    }
}
