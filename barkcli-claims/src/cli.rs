//! `barkcli claims` — deterministic coordination CLI.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::claim::ClaimRegistry;
use crate::dag::{DAGPlan, TaskNode};
use crate::ownership::verify_ownership;

const HELP: &str = "\
barkcli claims — Phase 2 deterministic coordination

Usage:
  barkcli claims acquire <card-id> <scope>...
  barkcli claims release <card-id>
  barkcli claims plan <plan.json>         Print topological order + ready leaves
  barkcli claims verify <card-id> <scope>...  Verify changed symbols in scope
";

pub fn run(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("--help");
    if sub == "--help" || sub == "-h" || sub == "help" {
        print!("{}", HELP);
        return Ok(());
    }
    let root = PathBuf::from(std::env::var("BARK_PROJECT_ROOT").unwrap_or_else(|_| ".".into()));
    match sub {
        "acquire" => {
            let card = args.get(1).ok_or_else(|| anyhow::anyhow!("card id required"))?;
            let scopes: Vec<String> = args.iter().skip(2).cloned().collect();
            let registry = ClaimRegistry::open(&root)?;
            let claim = registry.acquire(card, &scopes, &chrono_like_now())?;
            println!("{}", serde_json::to_string(&claim)?);
        }
        "release" => {
            let card = args.get(1).ok_or_else(|| anyhow::anyhow!("card id required"))?;
            ClaimRegistry::open(&root)?.release(card, &chrono_like_now())?;
            println!("released {}", card);
        }
        "plan" => {
            let path = args.get(1).ok_or_else(|| anyhow::anyhow!("plan.json required"))?;
            let text = std::fs::read_to_string(path)?;
            let plan: DAGPlan = serde_json::from_str(&text)?;
            println!("topological: {:?}", plan.topological_order()?);
            println!("ready: {:?}", plan.ready_leaves(&[], 5)?);
        }
        "verify" => {
            let scopes: Vec<String> = args.iter().skip(2).cloned().collect();
            let changed: Vec<String> = std::env::var("BARK_CHANGED_FILES")
                .unwrap_or_default()
                .split(',')
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect();
            let ok = verify_ownership(&root, &scopes, &changed)?;
            println!("ownership {}", if ok { "OK" } else { "FAILED" });
            if !ok {
                bail!("post-image symbols outside claimed scope");
            }
        }
        other => bail!("unknown claims subcommand '{}'", other),
    }
    Ok(())
}

fn chrono_like_now() -> String {
    // Std-only timestamp; deterministic enough for an audit field.
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs().to_string())
        .unwrap_or_else(|_| "0".to_string())
}

#[allow(dead_code)]
fn _task_node_shape(node: TaskNode) -> String {
    node.id
}
