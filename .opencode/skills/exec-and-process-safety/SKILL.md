---
name: exec-and-process-safety
description: How to spawn, supervise, sandbox and kill subprocesses in barkcli (agent CLIs, gate steps, git). Use this skill whenever code calls Command::new, spawn, kill, timeouts, stdin/stdout piping, environment variables passed to agents, sandboxing, or process cleanup, including when fixing hung runs, orphan processes, argument-length errors, leaked API keys, or Windows support.
---

# Exec and process safety

Agents run arbitrary tools; gate steps run code an LLM just wrote. Subprocess handling is where reliability and security meet, so it lives in one module and nowhere else.

## Rules
1. **One owner.** All agent and gate subprocesses go through `util/exec.rs` (create it if missing). No other `Command::new` for agents or gate steps.
2. **Process groups.** Unix: `process_group(0)` or the `command-group` crate. Windows: Job Object. Kill the group, not the pid.
3. **Escalation.** SIGTERM to the group, wait 5 s, SIGKILL. Never shell out to the `kill` binary.
4. **Deadlines.** Every spawn has `max_run_secs`; agent runs also have `idle_secs` (no output). A timeout is a typed event (`TimedOut`) that feeds the retry loop.
5. **Bounded output.** Stream to a log file; keep a tail in memory; cap total size. Use bounded channels so a chatty agent cannot exhaust memory.
6. **Prompts via stdin or file**, not argv (ARG_MAX, visible in `ps`).
7. **Least-privilege environment.** Start from an allowlist (PATH, HOME or temp HOME, locale, toolchain vars). Inject only the API keys the chosen provider needs. Gate steps get no secrets.
8. **Sandbox wrapper.** Wrap with `barkcli-sandbox` (Seatbelt on macOS, bubblewrap/Landlock on Linux). If unavailable, run unsandboxed but mark the run `sandbox: none` so the UI shows a badge.
9. **Cleanup on drop.** A handle that is dropped kills its group.

## Test recipe
- Step that sleeps 1h with a 2 s deadline: fails in under 5 s, `pgrep -g <pgid>` is empty.
- Child that spawns grandchildren: all die on interrupt.
- Prompt of 500 KB works.
- A test that reads `~/.ssh/id_rsa` or `curl`s out fails inside the sandbox.
- A run for provider A cannot see provider B's key.

## Pitfalls
- `Stdio::null()` for stdin means steering text is silently dropped; return `Unsupported` rather than `Ok`.
- Join reader threads before reporting completion, or the final output is lost.
- Windows needs separate handling; if you cannot support it yet, say so in the installer and docs.
