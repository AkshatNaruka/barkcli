use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::storage::board_dir::find_board_dir;
use crate::util::style;

/// Real on-disk state for the agent session hooks.
#[derive(Debug, Clone, Serialize)]
pub struct HooksStatus {
    pub opencode: bool,
    pub claude_code: bool,
    pub spec_sync: bool,
}

/// `barkcli hooks install [--agent opencode|claude-code|all]` — install agent
/// hooks that pipe session events into `barkcli session log`.
pub fn run_install(args: &[String]) -> Result<()> {
    let agents = parse_agents(args)?;
    let root = project_root()?;
    install_for_root(&root, &agents)
}

/// Install session hooks for a known project root. Used by the CLI and the
/// local app server; callers that need machine-readable results should follow
/// with [`status_for_root`].
pub fn install_for_root(root: &Path, agents: &[String]) -> Result<()> {
    for agent in agents {
        match agent.as_str() {
            "opencode" => install_opencode(root)?,
            "claude-code" => install_claude(root)?,
            other => anyhow::bail!("unknown agent '{}' (opencode | claude-code)", other),
        }
    }
    Ok(())
}

/// Install the standard hook set (opencode + claude-code).
pub fn install_default_for_root(root: &Path) -> Result<()> {
    install_for_root(root, &["opencode".to_string(), "claude-code".to_string()])
}

/// Read back the real hook files for a project root.
pub fn status_for_root(root: &Path) -> HooksStatus {
    let opencode = root.join(".opencode/plugins/barkcli.ts").exists();
    let claude = claude_hooks_installed(&root.join(".claude/settings.json"));
    let spec_sync = git_hook_contains_spec_sync(root).unwrap_or(false);
    HooksStatus {
        opencode,
        claude_code: claude,
        spec_sync,
    }
}

/// `barkcli hooks remove [--agent ...]` — remove installed hooks.
pub fn run_remove(args: &[String]) -> Result<()> {
    let agents = parse_agents(args)?;
    let root = project_root()?;

    for agent in &agents {
        match agent.as_str() {
            "opencode" => {
                let path = root.join(".opencode/plugins/barkcli.ts");
                if path.exists() {
                    std::fs::remove_file(&path).context("remove opencode plugin")?;
                    println!("{} {}", style::ok("Removed"), path.display());
                } else {
                    println!("{} no opencode plugin installed", style::muted("Skipped"));
                }
            }
            "claude-code" => {
                let path = root.join(".claude/settings.json");
                if path.exists() {
                    let mut settings: serde_json::Value = serde_json::from_str(
                        &std::fs::read_to_string(&path).context("read claude settings")?,
                    )
                    .unwrap_or(serde_json::json!({}));
                    if settings.get("hooks").is_some() {
                        settings.as_object_mut().unwrap().remove("hooks");
                        std::fs::write(&path, serde_json::to_string_pretty(&settings)?)
                            .context("write claude settings")?;
                        println!("{} hooks from {}", style::ok("Removed"), path.display());
                    } else {
                        println!("{} no claude hooks installed", style::muted("Skipped"));
                    }
                }
            }
            other => anyhow::bail!("unknown agent '{}' (opencode | claude-code)", other),
        }
    }
    Ok(())
}

/// `barkcli hooks status` — show what is installed.
pub fn run_status() -> Result<()> {
    let root = project_root()?;

    let opencode = root.join(".opencode/plugins/barkcli.ts").exists();
    let claude = claude_hooks_installed(&root.join(".claude/settings.json"));
    let spec_sync = root.join(".git/hooks/post-commit").exists() && git_hook_contains_spec_sync(&root)?;

    println!("{}", style::strong("Agent hooks:"));
    println!("  opencode:   {}", if opencode { style::ok("installed") } else { style::muted("not installed") });
    println!("  claude-code:{}", if claude { style::ok("installed") } else { style::muted("not installed") });
    println!("  spec-sync:  {}", if spec_sync { style::ok("installed") } else { style::muted("not installed") });
    Ok(())
}

/// `barkcli hooks trust` — trust the current project's `.board/config.json` lifecycle hooks.
pub fn run_trust() -> Result<()> {
    let board_dir = find_board_dir()?;
    let root = project_root()?;
    let config = crate::storage::config_store::read_config(&board_dir)?;
    let trust = crate::harness::lifecycle::trust_file()
        .ok_or_else(|| anyhow::anyhow!("no home directory for the hooks trust file"))?;
    crate::harness::lifecycle::trust_hooks_at(&trust, &root, &config.harness.hooks)?;
    println!(
        "{} trusted {} lifecycle hook(s) for {}",
        style::ok("✔"),
        config.harness.hooks.len(),
        root.display()
    );
    Ok(())
}

/// `barkcli hooks untrust` — revoke trust for the current project's `.board/config.json` hooks.
pub fn run_untrust() -> Result<()> {
    let root = project_root()?;
    let trust = crate::harness::lifecycle::trust_file()
        .ok_or_else(|| anyhow::anyhow!("no home directory for the hooks trust file"))?;
    crate::harness::lifecycle::untrust_hooks_at(&trust, &root)?;
    println!("{} revoked lifecycle hook trust for {}", style::ok("✔"), root.display());
    Ok(())
}

/// Check if the post-commit hook contains spec sync logic.
fn git_hook_contains_spec_sync(root: &Path) -> Result<bool> {
    let hook_path = root.join(".git/hooks/post-commit");
    if !hook_path.exists() {
        return Ok(false);
    }
    let content = std::fs::read_to_string(&hook_path).unwrap_or_default();
    Ok(content.contains("barkcli spec scan-stale"))
}

/// Install spec sync post-commit hook.
pub fn install_spec_sync(root: &PathBuf) -> Result<()> {
    let hooks_dir = root.join(".git/hooks");
    if !hooks_dir.exists() {
        anyhow::bail!("Not a git repository (no .git/hooks directory)");
    }

    let hook_path = hooks_dir.join("post-commit");
    let hook_content = if hook_path.exists() {
        let existing = std::fs::read_to_string(&hook_path).unwrap_or_default();
        if existing.contains("barkcli spec scan-stale") {
            println!("{} spec sync hook already installed", style::muted("Skipped"));
            return Ok(());
        }
        format!("{}\n{}", existing, SPEC_SYNC_HOOK)
    } else {
        format!("#!/bin/sh\n{}", SPEC_SYNC_HOOK)
    };

    std::fs::write(&hook_path, hook_content).context("write post-commit hook")?;

    // Make executable on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path)?.permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&hook_path, perms)?;
    }

    println!("{} spec sync hook installed", style::ok("Installed"));
    Ok(())
}

/// Remove spec sync from post-commit hook.
pub fn remove_spec_sync(root: &PathBuf) -> Result<()> {
    let hook_path = root.join(".git/hooks/post-commit");
    if !hook_path.exists() {
        println!("{} no post-commit hook found", style::muted("Skipped"));
        return Ok(());
    }

    let content = std::fs::read_to_string(&hook_path).unwrap_or_default();
    if !content.contains("barkcli spec scan-stale") {
        println!("{} spec sync hook not installed", style::muted("Skipped"));
        return Ok(());
    }

    let new_content = content
        .lines()
        .filter(|line| !line.contains("barkcli spec scan-stale") && !line.contains("# barkcli spec sync"))
        .collect::<Vec<_>>()
        .join("\n");

    std::fs::write(&hook_path, new_content).context("write post-commit hook")?;
    println!("{} spec sync hook removed", style::ok("Removed"));
    Ok(())
}

const SPEC_SYNC_HOOK: &str = r#"
# barkcli spec sync — detect stale requirements on code changes
if command -v barkcli >/dev/null 2>&1; then
  # Get files changed in this commit
  CHANGED_FILES=$(git diff --name-only HEAD~1 HEAD 2>/dev/null || echo "")
  if [ -n "$CHANGED_FILES" ]; then
    # Filter to only non-board files (code changes)
    CODE_FILES=$(echo "$CHANGED_FILES" | grep -v '\.board$' | grep -v '\.board/' || true)
    if [ -n "$CODE_FILES" ]; then
      barkcli spec scan-stale $CODE_FILES 2>/dev/null || true
    fi
  fi
fi
"#;

// ─── Helpers ─────────────────────────────────────

fn parse_agents(args: &[String]) -> Result<Vec<String>> {
    let mut agents: Vec<String> = vec![];
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--agent" || args[i] == "-a" {
            i += 1;
            if let Some(v) = args.get(i) {
                agents.push(v.to_lowercase());
            }
        }
        i += 1;
    }
    if agents.is_empty() {
        agents = vec!["all".into()];
    }
    if agents.iter().any(|a| a == "all") {
        return Ok(vec!["opencode".into(), "claude-code".into()]);
    }
    Ok(agents)
}

fn project_root() -> Result<PathBuf> {
    let board_dir = find_board_dir()?;
    board_dir
        .parent()
        .map(|p| p.to_path_buf())
        .context("fatal: .board is at filesystem root")
}

fn install_opencode(root: &Path) -> Result<()> {
    let dir = root.join(".opencode/plugins");
    std::fs::create_dir_all(&dir).context("create .opencode/plugins")?;
    let path = dir.join("barkcli.ts");
    std::fs::write(&path, OPENCODE_PLUGIN_TEMPLATE).context("write opencode plugin")?;
    println!("  {} {}", style::ok("Installed"), path.display());
    Ok(())
}

fn install_claude(root: &Path) -> Result<()> {
    let dir = root.join(".claude");
    std::fs::create_dir_all(&dir).context("create .claude")?;
    let path = dir.join("settings.json");

    let mut settings: serde_json::Value = if path.exists() {
        serde_json::from_str(&std::fs::read_to_string(&path).context("read claude settings")?)
            .unwrap_or(serde_json::json!({}))
    } else {
        serde_json::json!({})
    };

    settings["hooks"] = serde_json::json!({
        "Stop": [
            {
                "hooks": [
                    {
                        "type": "command",
                        "command": "barkcli session log --agent claude-code"
                    }
                ]
            }
        ]
    });

    std::fs::write(&path, serde_json::to_string_pretty(&settings)?).context("write claude settings")?;
    println!("  {} hooks into {}", style::ok("Installed"), path.display());
    Ok(())
}

fn claude_hooks_installed(path: &std::path::Path) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&content)
        .ok()
        .map(|v| v.get("hooks").is_some())
        .unwrap_or(false)
}

const OPENCODE_PLUGIN_TEMPLATE: &str = r#"// barkcli session capture plugin for OpenCode
// Installed by `barkcli hooks install --agent opencode`.
// Pipes user prompts + touched files into `barkcli session log` (agent
// session capture). Failures are silently ignored — never break the agent.
import type { Plugin } from "@opencode-ai/plugin"

export const BarkcliPlugin: Plugin = async ({ directory }) => {
  const seen = new Set<string>()
  let model: string | null = null
  let pendingPrompts: string[] = []
  const files = new Set<string>()

  function collectFilePaths(value: unknown, cwd: string) {
    if (typeof value !== "object" || value === null) return
    const entries = value as Record<string, unknown>
    for (const key of ["filePath", "file_path", "path", "uri", "file"]) {
      const v = entries[key]
      if (typeof v === "string" && v.length > 0) {
        let p = v
        if (p.startsWith("file://")) {
          try { p = decodeURIComponent(new URL(p).pathname) } catch { /* keep raw */ }
        }
        if (!p.startsWith("http://") && !p.startsWith("https://") && !p.startsWith("/dev/")) {
          p = p.replace(cwd + "/", "").replace(/^\.\//, "")
          if (!p.includes("\n") && p.length < 500) files.add(p)
        }
      }
    }
    for (const v of Object.values(entries)) {
      if (typeof v === "object" && v !== null) collectFilePaths(v, cwd)
    }
  }

  function call(payload: Record<string, unknown>) {
    try {
      const json = JSON.stringify(payload)
      const proc = Bun.spawn(
        ["sh", "-c", "if ! command -v barkcli >/dev/null 2>&1; then exit 0; fi; exec barkcli session log --agent opencode"],
        { cwd: directory, stdin: new Blob([json + "\n"]), stdout: "ignore", stderr: "ignore" },
      )
      proc.exited.catch(() => {})
    } catch {
      // never crash the agent
    }
  }

  function flush() {
    if (pendingPrompts.length === 0 && files.size === 0) return
    call({
      prompt: pendingPrompts.join("\n\n"),
      model: model ?? undefined,
      summary: pendingPrompts.length === 1 ? "single prompt" : `${pendingPrompts.length} prompts`,
      files: files.size > 0 ? [...files] : undefined,
    })
    pendingPrompts = []
  }

  return {
    event: async ({ event }) => {
      try {
        switch (event.type) {
          case "message.updated": {
            const msg = (event as any).properties?.info
            if (!msg) break
            if (msg.role === "assistant" && msg.modelID) model = msg.modelID
            if (msg.role === "user" && msg.text && !seen.has(msg.id)) {
              seen.add(msg.id)
              pendingPrompts.push(String(msg.text))
            }
            break
          }
          case "message.part.updated": {
            const part = (event as any).properties?.part
            if (!part?.messageID) break
            if (part.type === "text" && !seen.has(part.messageID)) {
              seen.add(part.messageID)
              pendingPrompts.push(String(part.text ?? ""))
            }
            if (part.type === "tool" || part.type === "step") {
              collectFilePaths(part.state?.input ?? part.input ?? part, directory)
            }
            break
          }
          case "session.status": {
            const props = (event as any).properties
            if (props?.status?.type !== "idle") break
            flush()
            break
          }
          case "server.instance.disposed": {
            flush()
            break
          }
        }
      } catch {
        // never crash the agent
      }
    },
  }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_root() -> PathBuf {
        std::env::temp_dir().join(format!("bark-hooks-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn install_is_real_and_idempotent() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();

        let before = status_for_root(&root);
        assert!(!before.opencode);
        assert!(!before.claude_code);

        install_default_for_root(&root).unwrap();
        let after = status_for_root(&root);
        assert!(after.opencode);
        assert!(after.claude_code);
        assert!(root.join(".opencode/plugins/barkcli.ts").exists());

        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".claude/settings.json")).unwrap())
                .unwrap();
        assert!(settings.get("hooks").is_some());

        // Re-running must not corrupt or duplicate the settings file.
        install_default_for_root(&root).unwrap();
        let settings_again: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(root.join(".claude/settings.json")).unwrap())
                .unwrap();
        assert_eq!(settings, settings_again);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_agent_is_rejected() {
        let root = temp_root();
        std::fs::create_dir_all(&root).unwrap();
        let error = install_for_root(&root, &["not-an-agent".into()]).unwrap_err();
        assert!(error.to_string().contains("unknown agent"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
