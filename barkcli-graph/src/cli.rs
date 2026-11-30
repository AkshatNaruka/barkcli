//! `barkcli graph` — local code intelligence CLI.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::graph::CodeGraph;
use crate::observe::{Observation, ObservationMasker};

const HELP: &str = "\
barkcli graph — Phase 3 code graph and observation masking

Usage:
  barkcli graph index [--max-files N]
  barkcli graph search <query>
  barkcli graph traverse <entity-id> [--hops N]
  barkcli graph slice <query>
  barkcli graph mask <run-id> <observations.json>
  barkcli graph memory retrieve <repo> <language> [--k N]
";

pub fn run(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("--help");
    if sub == "--help" || sub == "-h" || sub == "help" {
        print!("{}", HELP);
        return Ok(());
    }
    let root = PathBuf::from(std::env::var("BARK_PROJECT_ROOT").unwrap_or_else(|_| ".".into()));
    match sub {
        "index" => {
            let max = args
                .iter()
                .position(|arg| arg == "--max-files")
                .and_then(|i| args.get(i + 1))
                .and_then(|value| value.parse().ok())
                .unwrap_or(500);
            let graph = CodeGraph::open(&root)?;
            println!("indexed {} files", graph.index(&root, max)?);
        }
        "search" | "slice" => {
            let query = args.get(1).cloned().unwrap_or_default();
            let graph = CodeGraph::open(&root)?;
            let rows = if sub == "search" {
                graph.search(&query, 20)?
            } else {
                graph.slice(&query)?
            };
            println!("{}", serde_json::to_string_pretty(&rows)?);
        }
        "traverse" => {
            let id = args.get(1).cloned().unwrap_or_default();
            let hops = args
                .iter()
                .position(|arg| arg == "--hops")
                .and_then(|i| args.get(i + 1))
                .and_then(|value| value.parse().ok())
                .unwrap_or(2);
            let graph = CodeGraph::open(&root)?;
            println!("{}", serde_json::to_string_pretty(&graph.traverse(&id, hops)?)?);
        }
        "memory" => match args.get(1).map(String::as_str) {
            Some("retrieve") => {
                let repo = args.get(2).cloned().unwrap_or_default();
                let language = args.get(3).cloned().unwrap_or_default();
                let k = args
                    .iter()
                    .position(|arg| arg == "--k")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(4);
                let store = crate::memory::StrategyStore::open(&root)?;
                println!("{}", serde_json::to_string_pretty(&store.retrieve(&repo, &language, k)?)?);
            }
            _ => bail!("usage: barkcli graph memory retrieve <repo> <language>"),
        },
        "mask" => {
            let run_id = args.get(1).cloned().unwrap_or_default();
            let path = args.get(2).cloned().unwrap_or_default();
            let text = std::fs::read_to_string(path)?;
            let mut observations: Vec<Observation> = serde_json::from_str(&text)?;
            ObservationMasker::from_env().mask(&mut observations, &root, &run_id)?;
            println!("{}", serde_json::to_string_pretty(&observations)?);
        }
        other => bail!("unknown graph subcommand '{}'", other),
    }
    Ok(())
}
