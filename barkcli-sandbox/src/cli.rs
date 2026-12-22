//! `barkcli sandbox` — Phase 1 pre-execution security CLI.

use std::path::PathBuf;

use anyhow::{bail, Result};

use crate::hooks::{HookContext, HookEvent, HookRunner};
use crate::policy::Policy;
use crate::sandbox::SandboxPlan;

const HELP: &str = "\
barkcli sandbox — Phase 1 pre-execution security

Usage:
  barkcli sandbox policy show|init
  barkcli sandbox hook check <command> [--path p]...
  barkcli sandbox argv [--unsafe-no-sandbox] <command> [args...]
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
                let paths: Vec<String> = args
                    .iter()
                    .skip(3)
                    .filter(|arg| arg.starts_with("--path="))
                    .map(|arg| arg.trim_start_matches("--path=").to_string())
                    .collect();
                let result = HookRunner::new(policy).run(&HookContext {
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
            let mut rest = args.iter().skip(1).peekable();
            let mut unsafe_no_sandbox = false;
            while let Some(arg) = rest.peek() {
                if *arg == "--unsafe-no-sandbox" {
                    unsafe_no_sandbox = true;
                    rest.next();
                } else if *arg == "--" {
                    rest.next();
                    break;
                } else {
                    break;
                }
            }
            let command: Vec<String> = rest.cloned().collect();
            if command.is_empty() {
                bail!("usage: barkcli sandbox argv [--unsafe-no-sandbox] <command> [args...]");
            }
            let mut plan = SandboxPlan::from_env(&root, policy.readonly_paths);
            if unsafe_no_sandbox {
                plan.enabled = false;
            }
            match plan.command_argv(&command)? {
                Some(argv) => println!("{}", serde_json::to_string(&argv)?),
                None => println!("[] // sandbox disabled (backend {:?})", plan.backend),
            }
        }
        other => bail!("unknown sandbox subcommand '{}'", other),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn argv_allows_explicit_unsafe_no_sandbox_flag() {
        let args = vec![
            "argv".to_string(),
            "--unsafe-no-sandbox".to_string(),
            "echo".to_string(),
            "ok".to_string(),
        ];
        assert!(run(&args).is_ok());
    }

    #[test]
    fn argv_requires_a_command() {
        let args = vec!["argv".to_string()];
        assert!(run(&args).is_err());
    }
}
