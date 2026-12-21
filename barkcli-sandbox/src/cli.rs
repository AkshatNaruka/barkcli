//! `barkcli sandbox` — Phase 1 pre-execution security CLI.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::hooks::{HookContext, HookEvent, HookRunner};
use crate::policy::Policy;
use crate::sandbox::{SandboxPlan, SandboxBackend};

const HELP: &str = "\
barkcli sandbox — Phase 1 pre-execution security

Usage:
  barkcli sandbox policy show|init
  barkcli sandbox hook check <command> [--path p]...
  barkcli sandbox argv <command> [args...]
";

pub fn run(args: &[String]) -> Result<()> {
    let sub = args.first().map(String::as_str).unwrap_or("--help");
    if sub == "--help" || sub == "-h" || sub == "help" {
        print!("{}", HELP);
        return Ok(());
    }
    let root = PathBuf::from(std::env::var("BARK_PROJECT_ROOT").unwrap_or_else(|_| ".".into()));
    let policy = Policy::load(&root)?;
    match sub {
        "policy" => match args.get(1).map(String::as_str) {
            Some("show") => println!("{}", toml::to_string_pretty(&policy)?),
            Some("init") => {
                policy.save(&root)?;
                println!("wrote {}", Policy::path(&root).display());
            }
            _ => bail!("usage: barkcli sandbox policy show|init"),
        },
        "hook" => match args.get(1).map(String::as_str) {
            Some("check") => {
                let command = args.get(2).cloned().unwrap_or_default();
                let mut paths = Vec::new();
                let mut idx = 3;
                while idx < args.len() {
                    let arg = &args[idx];
                    if let Some(p) = arg.strip_prefix("--path=") {
                        paths.push(p.to_string());
                    } else if arg == "--path" {
                        if let Some(next) = args.get(idx + 1) {
                            paths.push(next.clone());
                            idx += 1;
                        }
                    }
                    idx += 1;
                }
                let result = HookRunner::with_root(policy, &root).run(&HookContext {
                    event: HookEvent::PreToolUse,
                    command,
                    paths,
                });
                println!("{}", serde_json::to_string_pretty(&result)?);
                if result.blocked {
                    bail!("command blocked by sandbox policy");
                }
            }
            _ => bail!("usage: barkcli sandbox hook check <command>"),
        },
        "argv" => {
            let command: Vec<String> = args.iter().skip(1).cloned().collect();
            let plan = SandboxPlan::from_env(policy.readonly_paths);
            match plan.command_argv(&command) {
                Some(argv) => println!("{}", serde_json::to_string(&argv)?),
                None => println!(
                    "[] // sandbox disabled (backend {:?})",
                    SandboxBackend::detect()
                ),
            }
        }
        other => bail!("unknown sandbox subcommand '{}'", other),
    }
    Ok(())
}
