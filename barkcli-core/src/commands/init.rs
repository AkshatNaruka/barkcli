use std::io::IsTerminal;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result};

use crate::models::Board;
use crate::storage::board_dir::ensure_board_dir;
use crate::storage::config_store::{init_config, read_config, write_config};
use crate::storage::board_file::write_board;
use crate::util::style;

const DEFAULT_BOARD: &str = "tasks";

/// `barkcli init [--yes|--no]` — set up barkcli + wire automations.
///
/// - `--yes`/`-y`: enable all automations without prompting (agents, CI).
/// - `--no`/`--minimal`: lean setup, current behavior (git hooks only).
/// - interactive TTY: ask per automation. Piped/non-TTY defaults to lean
///   so scripts never hang waiting on stdin.
pub fn run(args: &[String]) -> Result<()> {
    let board_dir = ensure_board_dir().context("failed to create .board directory")?;
    init_config(&board_dir).context("failed to create config.json")?;

    let project_root = board_dir.parent().unwrap();

    // Auto-create the default board
    let default_name = DEFAULT_BOARD;
    if !project_root.join(format!("{}.board", default_name)).exists() {
        let board = Board::new(default_name);
        write_board(default_name, &board)
            .context("failed to create default board")?;

        let mut config = read_config(&board_dir).unwrap_or_default();
        config.default_board = Some(default_name.to_string());
        write_config(&board_dir, &config)?;

        println!("{} default board '{}.board'", style::ok("Created"), default_name);
    }

    let gitignore_path = project_root.join(".gitignore");
    append_gitignore_entry(&gitignore_path, ".board/")?;

    install_git_hooks(project_root)?;
    install_board_merge_driver(project_root);

    // First-run bootstrap: an agent can only read the living context if the
    // file exists *and* its own instruction file points at it. Do both now so
    // the very first session starts warm, whichever tool is in use.
    bootstrap_agent_context(project_root, default_name);

    println!("{} board project in {}", style::ok("Initialized"), board_dir.display());
    println!("{} Try:", style::accent("Ready."));
    println!("  barkcli add \"Fix auth bug\" -p high");
    println!("  barkcli list");
    println!("  barkcli move <id> doing");
    println!("  barkcli context digest   # refresh project_context.md from tracked work");

    // Automation wiring: ask once, never again.
    wire_automations(args, project_root, &board_dir)?;

    // Hint about VS Code extension
    hint_vscode_extension();

    println!();
    println!("{} Open the web app to work without CLI commands:", style::accent("Autopilot."));
    println!("  barkcli serve --open   # type intent, approve plans, merge");

    Ok(())
}

/// Generate `project_context.md` and point every agent instruction file at it.
/// Idempotent — re-running init never duplicates or clobbers hand-written text.
fn bootstrap_agent_context(root: &Path, board: &str) {
    use crate::context_file::agents::{self, WireMode, WireStatus};

    let digest = crate::context_file::digest::run_digest_core(
        board,
        &crate::context_file::DigestOpts {
            quiet: true,
            ..Default::default()
        },
    );
    if let Err(error) = digest {
        eprintln!("  {} living context: {}", style::warn("Skipped"), error);
    }

    let files = agents::sync_agent_files(root, WireMode::Create);
    let wired: Vec<&str> = files
        .iter()
        .filter(|file| {
            matches!(
                file.status,
                WireStatus::Created | WireStatus::Updated | WireStatus::Synced
            )
        })
        .map(|file| file.path.as_str())
        .collect();
    if wired.is_empty() {
        println!(
            "  {} could not wire CLAUDE.md / AGENTS.md — run {}",
            style::warn("Note:"),
            style::accent("barkcli context wire --create")
        );
    } else {
        println!(
            "  {} agent files: {} {}",
            style::ok("Wired"),
            wired.join(", "),
            style::muted("(run `barkcli context wire --all` for every tool)")
        );
    }
}

/// Ask (or auto-answer) per automation. Never prompts when stdin is not a TTY.
fn wire_automations(args: &[String], root: &Path, board_dir: &Path) -> Result<()> {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let no = args.iter().any(|a| a == "--no" || a == "--minimal");
    let interactive = !yes && !no && std::io::stdin().is_terminal();

    // Returns true when the automation should be enabled.
    let decide = |name: &str, question: &str, def_yes: bool| -> bool {
        if yes {
            return true;
        }
        if no || !interactive {
            return false;
        }
        println!();
        println!("{} {}", style::accent(name), question);
        print!("  [{}] ", if def_yes { "Y/n" } else { "y/N" });
        use std::io::Write as _;
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() {
            return false;
        }
        match line.trim().to_lowercase().as_str() {
            "y" | "yes" => true,
            "n" | "no" => false,
            "" => def_yes,
            _ => def_yes,
        }
    };

    if decide(
        "Agent hooks",
        "Capture coding-agent sessions automatically (opencode + claude-code)?",
        true,
    ) {
        match super::hooks::run_install(&[]) {
            Ok(()) => println!("  {} agent session hooks", style::ok("Enabled")),
            Err(e) => eprintln!("  {} agent hooks: {}", style::warn("Skipped"), e),
        }
    }

    if decide(
        "Spec sync",
        "Flag stale requirements on every commit (post-commit scan)?",
        false,
    ) {
        match super::hooks::install_spec_sync(&root.to_path_buf()) {
            Ok(()) => println!("  {} spec stale-scan on commit", style::ok("Enabled")),
            Err(e) => eprintln!("  {} spec sync: {}", style::warn("Skipped"), e),
        }
    }

    if decide(
        "Context autosync",
        "Refresh code-context file status on every commit?",
        true,
    ) {
        let board = read_config(board_dir)
            .ok()
            .and_then(|c| c.default_board)
            .unwrap_or_else(|| DEFAULT_BOARD.to_string());
        match super::context::run_autosync(&board, &["on".to_string()]) {
            Ok(()) => println!("  {} context autosync for '{}'", style::ok("Enabled"), board),
            Err(e) => eprintln!("  {} context autosync: {}", style::warn("Skipped"), e),
        }
    }

    if decide(
        "Pre-push guard",
        "Run quick validation guard before git push?",
        true,
    ) {
        let hooks_dir = root.join(".git").join("hooks");
        if hooks_dir.is_dir() {
            let pre_push = hooks_dir.join("pre-push");
            if !pre_push.exists() {
                let content = "#!/bin/sh\nbarkcli guard --quick >/dev/null 2>&1 || exit 0\n";
                if std::fs::write(&pre_push, content).is_ok() {
                    #[cfg(unix)] {
                        use std::os::unix::fs::PermissionsExt;
                        if let Ok(m) = std::fs::metadata(&pre_push) {
                            let mut p = m.permissions();
                            p.set_mode(0o755);
                            let _ = std::fs::set_permissions(&pre_push, p);
                        }
                    }
                    println!("  {} pre-push guard hook", style::ok("Enabled"));
                }
            }
        }
    }

    if decide(
        "CI gate workflow",
        "Generate GitHub Actions workflow for PR acceptance gating?",
        false,
    ) {
        match install_ci_workflow(root) {
            Ok(()) => println!("  {} CI acceptance gate workflow", style::ok("Enabled")),
            Err(e) => eprintln!("  {} CI workflow: {}", style::warn("Skipped"), e),
        }
    }

    Ok(())
}

fn install_ci_workflow(root: &Path) -> Result<()> {
    let workflows_dir = root.join(".github").join("workflows");
    std::fs::create_dir_all(&workflows_dir).context("failed to create .github/workflows directory")?;
    let gate_yml = workflows_dir.join("bark-gate.yml");
    if !gate_yml.exists() {
        let content = r#"name: Bark Acceptance Gate

on:
  pull_request:
    branches: [main, master]
  push:
    branches: [main, master]

jobs:
  gate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Validate Bark Board & Gate
        run: |
          if [ -f "Cargo.toml" ]; then
            cargo test --all-targets
          elif [ -f "package.json" ]; then
            npm test --if-present
          fi
"#;
        std::fs::write(&gate_yml, content).context("writing bark-gate.yml")?;
        println!("  {} .github/workflows/bark-gate.yml", style::ok("Created"));
    }
    Ok(())
}

/// Let git merge `.board` files card-by-card (`barkcli merge-driver`), so two
/// branches that each add a card merge without a conflict. Only in git repos.
fn install_board_merge_driver(root: &Path) {
    if !root.join(".git").exists() {
        return;
    }
    let attrs = root.join(".gitattributes");
    let _ = append_gitignore_entry(&attrs, "*.board merge=barkcli");
    let git = |args: &[&str]| std::process::Command::new("git").args(args).current_dir(root).output();
    let _ = git(&["config", "merge.barkcli.name", "barkcli board merge"]);
    let _ = git(&["config", "merge.barkcli.driver", "barkcli merge-driver %O %A %B"]);
}

fn install_git_hooks(root: &Path) -> Result<()> {
    let hooks_dir = root.join(".git").join("hooks");
    if !hooks_dir.exists() {
        return Ok(());
    }

    let pre_commit = hooks_dir.join("pre-commit");
    if !pre_commit.exists() {
        let content = "#!/bin/sh\nbarkcli validate || exit 1\n";
        std::fs::write(&pre_commit, content).context("pre-commit hook")?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&pre_commit)?.permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&pre_commit, p).ok();
        }
        println!("  {} .git/hooks/pre-commit", style::ok("Installed"));
    }

    let commit_msg = hooks_dir.join("commit-msg");
    if !commit_msg.exists() {
        let content = "#!/bin/sh\n# board commit-msg hook template\n";
        std::fs::write(&commit_msg, content).context("commit-msg hook")?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&commit_msg)?.permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&commit_msg, p).ok();
        }
        println!("  {} .git/hooks/commit-msg", style::ok("Installed"));
    }

    // Auto-checkpoint: after every commit, save a checkpoint for any board
    // file that changed (commit-linked checkpoints).
    let post_commit = hooks_dir.join("post-commit");
    if !post_commit.exists() {
        let content = "#!/bin/sh\nbarkcli checkpoint save --auto >/dev/null 2>&1 || exit 0\n";
        std::fs::write(&post_commit, content).context("post-commit hook")?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&post_commit)?.permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&post_commit, p).ok();
        }
        println!("  {} .git/hooks/post-commit (auto-checkpoints)", style::ok("Installed"));
    }

    let pre_push = hooks_dir.join("pre-push");
    if !pre_push.exists() {
        let content = "#!/bin/sh\nbarkcli guard --quick >/dev/null 2>&1 || exit 0\n";
        std::fs::write(&pre_push, content).context("pre-push hook")?;
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&pre_push)?.permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&pre_push, p).ok();
        }
        println!("  {} .git/hooks/pre-push (guard validation)", style::ok("Installed"));
    }

    Ok(())
}

fn hint_vscode_extension() {
    // Check if VS Code CLI is available
    let vscode_cmd = if Command::new("code").arg("--version").output().is_ok() {
        "code"
    } else if Command::new("code-insiders").arg("--version").output().is_ok() {
        "code-insiders"
    } else {
        return; // No VS Code CLI found, skip hint
    };

    // Check if extension is already installed
    let extension_id = "barkcli.barkcli-vscode";
    let installed = Command::new(vscode_cmd)
        .args(["--list-extensions"])
        .output()
        .map(|o| {
            let stdout = String::from_utf8_lossy(&o.stdout);
            stdout.lines().any(|l| l.eq_ignore_ascii_case(extension_id))
        })
        .unwrap_or(false);

    if !installed {
        println!();
        println!(
            "{} VS Code extension not detected.",
            style::warn("Note:")
        );
        println!(
            "  Run {} to install the kanban editor for .board files:",
            style::accent("barkcli vscode-install")
        );
    }
}

fn append_gitignore_entry(path: &Path, entry: &str) -> Result<()> {
    let content = if path.exists() {
        let existing = std::fs::read_to_string(path).unwrap_or_default();
        if existing.lines().any(|l| l.trim() == entry) { return Ok(()); }
        if !existing.ends_with('\n') {
            format!("{}\n{}\n", existing, entry)
        } else {
            format!("{}{}\n", existing, entry)
        }
    } else {
        format!("{}\n", entry)
    };
    std::fs::write(path, &content).context("failed to update .gitignore")?;
    Ok(())
}
