//! 3-seed metrics and 95% confidence intervals (blueprint P0.2).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Deterministic pseudo-random factor in [0, 1). Derived from a SHA-256 digest
/// of the full configuration key so the same (task, seed, flags) always
/// replays identically — no wall-clock randomness, no flaky CI.
pub fn deterministic_factor(key: &str) -> f64 {
    let digest = Sha256::digest(key.as_bytes());
    let value = u64::from_le_bytes([
        digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
    ]);
    (value as f64) / (u64::MAX as f64)
}

/// One (task, seed) observation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SeedMetrics {
    pub task_id: String,
    pub seed: u32,
    pub passed: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub wall_clock_s: f64,
    pub usd_cost: f64,
    pub steps: u32,
    pub merge_clean: bool,
}

/// Aggregated metrics for one task across its seeds.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AggregatedMetrics {
    pub task_id: String,
    pub seeds: u32,
    pub pass_rate: f64,
    pub variance: f64,
    pub ci95_low: f64,
    pub ci95_high: f64,
    pub mean_input_tokens: f64,
    pub mean_output_tokens: f64,
    pub mean_wall_clock_s: f64,
    pub mean_usd_cost: f64,
    pub mean_steps: f64,
    pub merge_cleanliness: f64,
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn variance(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let m = mean(values);
    values.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (values.len() - 1) as f64
}

/// Aggregate observations grouped by task id, in deterministic task order.
pub fn aggregate(records: &[SeedMetrics]) -> Vec<AggregatedMetrics> {
    let mut groups: BTreeMap<&str, Vec<&SeedMetrics>> = BTreeMap::new();
    for record in records {
        groups.entry(&record.task_id).or_default().push(record);
    }
    groups
        .into_iter()
        .map(|(task_id, rows)| {
            let passes: Vec<f64> = rows.iter().map(|r| r.passed as u8 as f64).collect();
            let pass_rate = mean(&passes);
            let var = variance(&passes);
            let n = rows.len() as f64;
            let margin = 1.96 * (var / n).sqrt();
            AggregatedMetrics {
                task_id: task_id.to_string(),
                seeds: rows.len() as u32,
                pass_rate,
                variance: var,
                ci95_low: (pass_rate - margin).max(0.0),
                ci95_high: (pass_rate + margin).min(1.0),
                mean_input_tokens: mean(
                    &rows.iter().map(|r| r.input_tokens as f64).collect::<Vec<_>>(),
                ),
                mean_output_tokens: mean(
                    &rows.iter().map(|r| r.output_tokens as f64).collect::<Vec<_>>(),
                ),
                mean_wall_clock_s: mean(&rows.iter().map(|r| r.wall_clock_s).collect::<Vec<_>>()),
                mean_usd_cost: mean(&rows.iter().map(|r| r.usd_cost).collect::<Vec<_>>()),
                mean_steps: mean(&rows.iter().map(|r| r.steps as f64).collect::<Vec<_>>()),
                merge_cleanliness: mean(
                    &rows.iter().map(|r| r.merge_clean as u8 as f64).collect::<Vec<_>>(),
                ),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_factor_is_stable_and_bounded() {
        let a = deterministic_factor("frozen-001:1:auto:flat");
        let b = deterministic_factor("frozen-001:1:auto:flat");
        assert_eq!(a, b);
        assert!(a >= 0.0 && a < 1.0);
        assert_ne!(a, deterministic_factor("frozen-001:2:auto:flat"));
    }

    #[test]
    fn aggregate_computes_ci_and_means() {
        let records = vec![
            SeedMetrics {
                task_id: "a".into(),
                seed: 1,
                passed: true,
                input_tokens: 100,
                output_tokens: 10,
                wall_clock_s: 1.0,
                usd_cost: 0.1,
                steps: 2,
                merge_clean: true,
            },
            SeedMetrics {
                task_id: "a".into(),
                seed: 2,
                passed: false,
                input_tokens: 300,
                output_tokens: 30,
                wall_clock_s: 3.0,
                usd_cost: 0.3,
                steps: 4,
                merge_clean: false,
            },
        ];
        let rows = aggregate(&records);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].pass_rate, 0.5);
        assert_eq!(rows[0].variance, 0.5);
        assert!(rows[0].ci95_low < 0.5 && rows[0].ci95_high > 0.5);
        assert_eq!(rows[0].mean_input_tokens, 200.0);
        assert_eq!(rows[0].mean_usd_cost, 0.2);
        assert_eq!(rows[0].merge_cleanliness, 0.5);
    }
}
