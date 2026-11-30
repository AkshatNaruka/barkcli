//! `barkcli eval` command (blueprint P0 exit criterion).

use anyhow::{bail, Result};

use crate::ablation::{AblationConfig, AblationMatrix};
use crate::runner::{run_frozen, run_matrix, EvalConfig};

const HELP: &str = "\
barkcli eval — Phase 0 evaluation foundation

Usage:
  barkcli eval run [--seeds N] [--tasks N] [--json] [--matrix]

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
