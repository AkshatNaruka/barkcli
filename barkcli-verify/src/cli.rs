//! `barkcli verify-gate` — Phase 1 enforcement CLI.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::contract::EvalContract;
use crate::lint::scan_for_cheats;
use crate::oracle::{default_baseline_paths, OracleLock};

const HELP: &str = "\
barkcli verify-gate — Phase 1 gate integrity

Usage:
  barkcli verify-gate oracle pin [--paths p1,p2]
  barkcli verify-gate oracle check
  barkcli verify-gate contract init <card-id> <criterion>...
  barkcli verify-gate lint <file>...
";

/// Entry point used by `barkcli-cli`.
pub fn run(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("--help");
    if sub == "--help" || sub == "-h" || sub == "help" {
        print!("{}", HELP);
        return Ok(());
    }
    let root = PathBuf::from(std::env::var("BARK_PROJECT_ROOT").unwrap_or_else(|_| ".".into()));
    match sub {
        "oracle" => match args.get(1).map(String::as_str) {
            Some("pin") => {
                let paths = args
                    .get(2)
                    .map(|value| value.split(',').map(str::to_string).collect())
                    .unwrap_or_else(default_baseline_paths);
                let lock = OracleLock::pin(&root, &paths)?;
                lock.save(&root)?;
                println!("pinned {} baseline files", lock.files.len());
            }
            Some("check") => {
                let lock = OracleLock::load(&root)?;
                let report = lock.verify(&root)?;
                println!(
                    "oracle {} | modified {:?} | deleted {:?} | scratch {:?}",
                    if report.ok() { "OK" } else { "FAILED" },
                    report.modified,
                    report.deleted,
                    report.scratch_created
                );
                if !report.ok() {
                    bail!("baseline oracle changed");
                }
            }
            _ => bail!("usage: barkcli verify-gate oracle pin|check"),
        },
        "contract" => match args.get(1).map(String::as_str) {
            Some("init") => {
                let card_id = args
                    .get(2)
                    .ok_or_else(|| anyhow::anyhow!("contract init needs a card id"))?;
                let names: Vec<String> = args.iter().skip(3).cloned().collect();
                if names.is_empty() {
                    bail!("contract init needs at least one criterion");
                }
                let contract = EvalContract::new(card_id, &names);
                contract.save(&root)?;
                println!("contract for {} initialised with {} failing criteria", card_id, names.len());
            }
            _ => bail!("usage: barkcli verify-gate contract init <card-id> <criterion>..."),
        },
        "lint" => {
            let paths: Vec<String> = args.iter().skip(1).cloned().collect();
            if paths.is_empty() {
                bail!("lint needs at least one file");
            }
            let lints = scan_for_cheats(&root, &paths, &[".rs", ".ts", ".tsx", ".py"])?;
            for lint in &lints {
                println!("{:?} {}:{} {}", lint.kind, lint.path, lint.line, lint.snippet);
            }
            println!("{} cheat lint(s)", lints.len());
        }
        other => bail!("unknown verify-gate subcommand '{}'", other),
    }
    Ok(())
}
