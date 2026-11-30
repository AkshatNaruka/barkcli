//! Karpathy-style metric ratchet (blueprint P6.1 / Loop 1).

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizeIteration {
    pub id: String,
    pub metric_before: f64,
    pub metric_after: f64,
    pub tests_green: bool,
    pub kept: bool,
    /// Simplicity rule: at equal metrics, prefer the diff that deletes code.
    pub lines_delta: i64,
}

/// Keep a commit only when the metric improves *and* the full test suite is
/// green. At equal metric performance prefer a simplification.
pub fn ratchet(before: f64, after: f64, tests_green: bool, lines_delta: i64) -> bool {
    if !tests_green {
        return false;
    }
    if after > before {
        return true;
    }
    (after - before).abs() < 1e-9 && lines_delta < 0
}

/// Append one row to `results.tsv` (metric, delta, kept, note).
pub fn append_results(root: &Path, iteration: &OptimizeIteration) -> Result<()> {
    let path = root.join("results.tsv");
    let header = if !path.exists() {
        "iteration\tmetric_before\tmetric_after\tdelta\tkept\tlines_delta\n"
    } else {
        ""
    };
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    file.write_all(header.as_bytes())?;
    writeln!(
        file,
        "{}\t{:.6}\t{:.6}\t{:.6}\t{}\t{}",
        iteration.id,
        iteration.metric_before,
        iteration.metric_after,
        iteration.metric_after - iteration.metric_before,
        iteration.kept,
        iteration.lines_delta
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratchet_rejects_regressions_and_red_tests() {
        assert!(ratchet(1.0, 1.1, true, 10));
        assert!(!ratchet(1.0, 1.1, false, 10));
        assert!(!ratchet(1.0, 0.9, true, -50));
        assert!(ratchet(1.0, 1.0, true, -5));
        assert!(!ratchet(1.0, 1.0, true, 5));
    }

    #[test]
    fn results_tsv_is_append_only() {
        let root = std::env::temp_dir().join(format!("bark_opt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let iteration = OptimizeIteration {
            id: "i1".into(),
            metric_before: 1.0,
            metric_after: 1.2,
            tests_green: true,
            kept: true,
            lines_delta: -3,
        };
        append_results(&root, &iteration).unwrap();
        append_results(&root, &iteration).unwrap();
        let text = std::fs::read_to_string(root.join("results.tsv")).unwrap();
        assert_eq!(text.lines().count(), 3);
        std::fs::remove_dir_all(root).ok();
    }
}
