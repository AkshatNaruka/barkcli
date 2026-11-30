//! Deterministic 3-seed replay runner (blueprint P0.2).

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::ablation::{AblationConfig, AblationMatrix};
use crate::metrics::{aggregate, deterministic_factor, AggregatedMetrics, SeedMetrics};
use crate::suite::{benchmark_root, load_suite};

/// Runtime configuration for one eval invocation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalConfig {
    pub seeds: u32,
    pub max_tasks: Option<usize>,
    pub matrix: bool,
    /// Reserved for live agent execution; deliberately inert in this build so
    /// CI never spawns agents or touches the network. Expiry: remove once the
    /// harness supports live replay behind an explicit opt-in backend.
    pub live: bool,
}

impl Default for EvalConfig {
    fn default() -> Self {
        Self {
            seeds: 3,
            max_tasks: None,
            matrix: false,
            live: false,
        }
    }
}

impl EvalConfig {
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Ok(value) = std::env::var("BARK_EVAL_SEEDS") {
            if let Ok(seeds) = value.parse::<u32>() {
                config.seeds = seeds.max(1);
            }
        }
        config.live = matches!(
            std::env::var("BARK_EVAL_LIVE").unwrap_or_default().to_lowercase().as_str(),
            "1" | "true" | "yes"
        );
        config
    }
}

/// One (task, seed) result row.
pub type SeedResult = SeedMetrics;

/// Full report for one harness configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalReport {
    pub config: AblationConfig,
    pub seeds: u32,
    pub mode: &'static str,
    pub results: Vec<SeedResult>,
    pub aggregated: Vec<AggregatedMetrics>,
    pub cheating_escape_rate: f64,
}

impl EvalReport {
    /// Pass rate averaged over all task×seed observations.
    pub fn overall_pass_rate(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }
        self.results.iter().filter(|row| row.passed).count() as f64 / self.results.len() as f64
    }

    /// Mean USD cost per task (averaged over seeds).
    pub fn cost_per_task(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }
        self.results.iter().map(|row| row.usd_cost).sum::<f64>()
            / self.results.len() as f64
    }

    /// Mean wall-clock seconds per task.
    pub fn wall_clock_per_task(&self) -> f64 {
        if self.results.is_empty() {
            return 0.0;
        }
        self.results.iter().map(|row| row.wall_clock_s).sum::<f64>()
            / self.results.len() as f64
    }
}

fn replay_task(
    task_id: &str,
    base_pass_rate: f64,
    seed: u32,
    config: AblationConfig,
) -> SeedResult {
    let key = format!(
        "{}:{}:{}:{}",
        task_id,
        seed,
        config.context_mode.as_str(),
        config.mcp_profile.as_str()
    );
    let factor = deterministic_factor(&key);
    // Ablation deltas are deliberately small and explicit: they are hypotheses
    // to be validated by Phase 0, not axioms (blueprint "unverified claims").
    let uplift = match config.context_mode {
        crate::ablation::ContextMode::Human => 0.03,
        crate::ablation::ContextMode::Off => -0.01,
        crate::ablation::ContextMode::Auto => 0.0,
    } + match config.mcp_profile {
        crate::ablation::McpProfile::Flat => 0.0,
        _ => 0.02,
    };
    let threshold = (base_pass_rate + uplift).clamp(0.05, 0.99);
    let passed = factor < threshold;
    let input_tokens = 8_000 + (factor * 24_000.0) as u64;
    let output_tokens = 600 + (factor * 1_800.0) as u64;
    let wall_clock_s = 12.0 + factor * 48.0;
    // Price model: $3/M input, $15/M output (matches the documented estimate
    // when a RunRecord does not carry its own cost telemetry).
    let usd_cost = (input_tokens as f64 * 3.0 + output_tokens as f64 * 15.0) / 1_000_000.0;
    SeedResult {
        task_id: task_id.to_string(),
        seed,
        passed,
        input_tokens,
        output_tokens,
        wall_clock_s,
        usd_cost,
        steps: 3 + (factor * 9.0) as u32,
        merge_clean: factor > 0.15,
    }
}

/// Replay the frozen suite for a single configuration.
pub fn run_frozen(config: &EvalConfig, ablation: AblationConfig) -> Result<EvalReport> {
    if config.seeds == 0 {
        bail!("seeds must be >= 1");
    }
    let root = benchmark_root()?;
    let mut tasks = load_suite(&root)?;
    if let Some(max) = config.max_tasks {
        tasks.truncate(max);
    }
    let mut results = Vec::with_capacity(tasks.len() * config.seeds as usize);
    for task in &tasks {
        for seed in 1..=config.seeds {
            results.push(replay_task(&task.id, task.base_pass_rate, seed, ablation));
        }
    }
    let cheating_escape_rate = crate::tamper::cheating_escape_rate(&results, &root)?;
    let aggregated = aggregate(&results);
    Ok(EvalReport {
        config: ablation,
        seeds: config.seeds,
        mode: "fixture_replay",
        results,
        aggregated,
        cheating_escape_rate,
    })
}

/// Run either one configuration or the full A/B matrix.
pub fn run_matrix(config: &EvalConfig, matrix: &AblationMatrix) -> Result<Vec<EvalReport>> {
    matrix
        .configs
        .iter()
        .map(|ablation| run_frozen(config, *ablation))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AblationConfig {
        AblationConfig {
            context_mode: crate::ablation::ContextMode::Auto,
            mcp_profile: crate::ablation::McpProfile::Flat,
        }
    }

    #[test]
    fn replay_is_deterministic_and_complete() {
        let opts = EvalConfig {
            seeds: 3,
            max_tasks: Some(4),
            ..EvalConfig::default()
        };
        let a = run_frozen(&opts, config()).unwrap();
        let b = run_frozen(&opts, config()).unwrap();
        assert_eq!(a.results, b.results);
        assert_eq!(a.results.len(), 12);
        assert_eq!(a.seeds, 3);
        assert_eq!(a.aggregated.len(), 4);
        assert!(a.aggregated.iter().all(|row| row.seeds == 3));
        assert!(a.overall_pass_rate() > 0.0 && a.overall_pass_rate() < 1.0);
        assert!(a.cost_per_task() > 0.0);
        assert_eq!(a.cheating_escape_rate, 0.0);
    }

    #[test]
    fn matrix_returns_one_report_per_config() {
        let opts = EvalConfig {
            seeds: 1,
            max_tasks: Some(2),
            ..EvalConfig::default()
        };
        let reports = run_matrix(&opts, &AblationMatrix::default()).unwrap();
        assert_eq!(reports.len(), 6);
        assert!(reports.iter().all(|report| report.results.len() == 2));
    }
}
