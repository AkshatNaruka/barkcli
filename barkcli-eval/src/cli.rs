//! `barkcli eval` command (blueprint P0 exit criterion).

use anyhow::{bail, Result};

use crate::ablation::{AblationConfig, AblationMatrix};
use crate::runner::{run_frozen, run_matrix, EvalConfig};

const HELP: &str = "\
barkcli eval — Phase 0 evaluation foundation

Usage:
  barkcli eval run [--seeds N] [--tasks N] [--json] [--matrix]
  barkcli eval race [--seeds N]   Fail-only multi-attempt demo
  barkcli eval meta               Offline trace proposals (human approval required)
  barkcli eval optimize --metric-before X --metric-after Y [--tests-green] [--lines-delta N]
  barkcli eval refine snapshot    Snapshot mutable harness state
  barkcli eval export --run-id ID [--format verifiers|lego-rl]

Flags:
  --seeds N     Seeds per task (default 3, or BARK_EVAL_SEEDS)
  --tasks N     Limit to the first N frozen tasks
  --json        Emit full machine-readable reports
  --matrix      Run the A/B ablation matrix (or BARK_EVAL_MATRIX=1)
  --help        Show this help

Env:
  BARK_CONTEXT_MODE=auto|human|off
  BARK_MCP_PROFILE=flat|planner|coder|evaluator
  BARK_EVAL_LIVE=1   Reserved for live agents (inert in fixture replay)
";

/// Entry point used by `barkcli-cli`'s flat dispatch.
pub fn run(args: &[String]) -> Result<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("--help");
    if subcommand == "--help" || subcommand == "-h" || subcommand == "help" {
        print!("{}", HELP);
        return Ok(());
    }
    if subcommand == "race" {
        let seeds: usize = args
            .iter()
            .position(|arg| arg == "--seeds")
            .and_then(|i| args.get(i + 1))
            .and_then(|value| value.parse().ok())
            .unwrap_or(3);
        let opts = EvalConfig {
            seeds: seeds as u32,
            max_tasks: Some(1),
            ..EvalConfig::default()
        };
        let report = run_frozen(&opts, AblationConfig::from_env())?;
        let attempts = report
            .results
            .into_iter()
            .map(|row| crate::race::RaceAttempt {
                id: format!("seed-{}", row.seed),
                execution_passed: row.passed,
                diff: format!("frozen task {}", row.task_id),
                trajectory: format!("steps={} merge_clean={}", row.steps, row.merge_clean),
                usd_cost: row.usd_cost,
            })
            .collect();
        let result = crate::race::race(attempts, true, seeds);
        println!("{}", serde_json::to_string_pretty(&result)?);
        return Ok(());
    }
    if subcommand == "optimize" {
        let flag = |name: &str| args.iter().position(|arg| arg == name);
        let before: f64 = flag("--metric-before")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let after: f64 = flag("--metric-after")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.0);
        let tests_green = args.iter().any(|arg| arg == "--tests-green");
        let lines_delta: i64 = flag("--lines-delta")
            .and_then(|i| args.get(i + 1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let kept = crate::optimize::ratchet(before, after, tests_green, lines_delta);
        let iteration = crate::optimize::OptimizeIteration {
            id: format!("opt-{}", crate::metrics::deterministic_factor(&format!("{before}:{after}:{lines_delta}"))),
            metric_before: before,
            metric_after: after,
            tests_green,
            kept,
            lines_delta,
        };
        crate::optimize::append_results(&std::path::PathBuf::from("."), &iteration)?;
        println!("{}", serde_json::to_string_pretty(&iteration)?);
        return Ok(());
    }
    if subcommand == "refine" {
        let snapshot = crate::refine::snapshot(&std::path::PathBuf::from("."))?;
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        return Ok(());
    }
    if subcommand == "export" {
        let run_id = args
            .iter()
            .position(|arg| arg == "--run-id")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_default();
        if run_id.is_empty() {
            bail!("export requires --run-id");
        }
        let format = args
            .iter()
            .position(|arg| arg == "--format")
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap_or_else(|| "verifiers".to_string());
        let root = crate::suite::benchmark_root()?;
        let record = crate::export::export_run(&root, &run_id, &format)?;
        println!("{}", serde_json::to_string_pretty(&record)?);
        return Ok(());
    }
    if subcommand == "meta" {
        let root = crate::suite::benchmark_root()?;
        let proposals = crate::meta::propose_from_traces(&root, 20)?;
        println!("{}", serde_json::to_string_pretty(&proposals)?);
        return Ok(());
    }
    if subcommand != "run" {
        bail!("unknown eval subcommand '{}'; try `barkcli eval --help`", subcommand);
    }

    let mut opts = EvalConfig::from_env();
    let mut json = false;
    let mut matrix = AblationMatrix::enabled() || args.iter().any(|arg| arg == "--matrix");
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--seeds" => {
                i += 1;
                opts.seeds = args
                    .get(i)
                    .ok_or_else(|| anyhow::anyhow!("--seeds requires a value"))?
                    .parse()
                    .map_err(|_| anyhow::anyhow!("--seeds must be an integer"))?;
                if opts.seeds == 0 {
                    bail!("--seeds must be >= 1");
                }
            }
            "--tasks" => {
                i += 1;
                opts.max_tasks = Some(
                    args.get(i)
                        .ok_or_else(|| anyhow::anyhow!("--tasks requires a value"))?
                        .parse()
                        .map_err(|_| anyhow::anyhow!("--tasks must be an integer"))?,
                );
            }
            "--json" => json = true,
            "--matrix" => matrix = true,
            flag if flag.starts_with('-') => bail!("unknown flag '{}'; try `barkcli eval --help`", flag),
            _ => {}
        }
        i += 1;
    }

    if matrix {
        let reports = run_matrix(&opts, &AblationMatrix::default())?;
        if json {
            println!("{}", serde_json::to_string_pretty(&reports)?);
            return Ok(());
        }
        println!("Phase 0 ablation matrix — {} configurations", reports.len());
        for report in &reports {
            print_report(report);
        }
    } else {
        let ablation = AblationConfig::from_env();
        let report = run_frozen(&opts, ablation)?;
        if json {
            println!("{}", serde_json::to_string_pretty(&report)?);
            return Ok(());
        }
        print_report(&report);
    }
    Ok(())
}

fn print_report(report: &crate::runner::EvalReport) {
    let observations = report.results.len();
    let tasks = report.aggregated.len();
    println!(
        "config {}:{} | {} tasks × {} seeds | pass_rate {:.3} | cost/task ${:.3} | wall/task {:.1}s | CI95 [{:.3}, {:.3}] | cheating_escape_rate {:.3}",
        report.config.context_mode.as_str(),
        report.config.mcp_profile.as_str(),
        tasks,
        report.seeds,
        report.overall_pass_rate(),
        report.cost_per_task(),
        report.wall_clock_per_task(),
        report
            .aggregated
            .iter()
            .map(|row| row.ci95_low)
            .sum::<f64>()
            / tasks.max(1) as f64,
        report
            .aggregated
            .iter()
            .map(|row| row.ci95_high)
            .sum::<f64>()
            / tasks.max(1) as f64,
        report.cheating_escape_rate,
    );
    let _ = observations;
}
