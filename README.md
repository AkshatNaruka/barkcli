<div align="center">

# 🐕 barkcli

**The management layer for AI agents.**

You decide *what* gets built. Agents propose plans, do the work, and report back. barkcli runs the pipeline: **intake → plan → dispatch → review → merge**. Tasks, specs, memory, skills, and agent runs live in your repo — no cloud, no accounts, no subscriptions.

<img src=".github/assets/social-card@2x.png" alt="barkcli — the management layer for AI agents" width="640" />

[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Crate](https://img.shields.io/crates/v/barkcli)](https://crates.io/crates/barkcli)
[![Rust](https://img.shields.io/badge/rust-1.75%2B-orange.svg)](https://www.rust-lang.org)
[![macOS](https://img.shields.io/badge/platform-macOS-lightgrey.svg)](#)
[![Linux](https://img.shields.io/badge/platform-Linux-lightgrey.svg)](#)
[![Version](https://img.shields.io/github/v/release/AkshatNaruka/barkcli)](https://github.com/AkshatNaruka/barkcli/releases)
[![CI](https://github.com/AkshatNaruka/barkcli/actions/workflows/ci.yml/badge.svg)](https://github.com/AkshatNaruka/barkcli/actions/workflows/ci.yml)
[![PRs Welcome](https://img.shields.io/badge/PRs-welcome-brightgreen.svg)](CONTRIBUTING.md)

[Install](#install) · [Quick Start](#quick-start) · [Docs](https://akshatnaruka.github.io/barkcli/docs) · [Web App](https://akshatnaruka.github.io/barkcli) · [Live Site](https://akshatnaruka.github.io/barkcli/) · [Live Web Demo](https://akshatnaruka.github.io/barkcli/app/) · [Comparisons](https://akshatnaruka.github.io/barkcli/compare) · [Discussions](https://github.com/AkshatNaruka/barkcli/discussions)

</div>

---

## Table of Contents

- [Why barkcli?](#why-barkcli)
- [Features](#features)
- [Interactive Threads & Live Surfaces](#interactive-threads--live-surfaces)
- [Modern T3-Style Analytics](#modern-t3-style-analytics)
- [Trust layer](#trust-layer)
- [Collective memory](#collective-memory)
- [Screenshots](#screenshots)
- [Install](#install)
- [Quick Start](#quick-start)
- [The Autopilot Loop](#the-autopilot-loop)
- [CLI Reference](#cli-reference)
- [AI Agent Integration](#ai-agent-integration)
- [Interfaces](#interfaces)
- [Documentation](#documentation)
- [Benchmarks & Comparisons](#benchmarks--comparisons)
- [Architecture](#architecture)
- [Development](#development)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [Community](#community)
- [License](#license)

---

## Why barkcli?

Intent in, plans out. barkcli is **the management layer for AI agents**: humans write intent, agents propose plans, each agent works in an isolated git worktree, your tests are the acceptance gate, and only passing branches merge. Tasks, specs, memory, skills, and agent runs live in your repo — no cloud, no accounts, no subscriptions.

| Serial Terminal CLIs (Claude Code, OpenCode, Codex) | barkcli Management Layer |
|---|---|
| **Single Working Tree**: Agents mutate your current uncommitted files directly, causing dirty diffs, conflicts, and state contamination. | **Isolated Git Worktrees**: Every agent attempt runs inside an isolated git worktree under `.worktrees/`. Bark's native agent tools run under an OS sandbox (macOS `sandbox-exec` seatbelt / Linux bubblewrap) with a visible enforcement badge; CLI providers keep their own sandbox flags. Your active working tree remains untouched. |
| **Self-Reported Success**: "I have fixed the issue" (often hallucinated or untested). | **Acceptance Gate as True Contract**: Done = project tests pass in the worktree (`cargo test`, `pytest`, `npm test`). No pass = no merge. |
| **Serial Babysitting**: Runs one task at a time; you wait in a terminal loop. | **Parallel Pool & Merge Train**: `--agents N` spawns parallel worktrees. Passing branches merge in order; conflicted branches re-run solo. |
| **Context Amnesia**: Every new chat window starts from scratch or drowns in pasted context. | **Living Context & 4-Tier Memory**: Self-healing `project_context.md` + long-term gotchas and conventions persist across agent sessions. |
| **Zero Audit Trail**: Cloud blackbox or lost scrollback. | **Deterministic Trust Layer**: `barkcli guard` scans for leaked secrets and hazardous patterns; SHA-256 receipts verify exactly what shipped. |

---

## Features

| | |
|---|---|
| **[Collective memory](https://akshatnaruka.github.io/barkcli/features/collective-memory)** | Every agent run becomes a node in a local contribution graph (.board/runs). Nodes earn evidence from independent verification and reuse, recommendations rank under-explored work, and the strongest verified results go into every agent's context. |
| **[Real local-agent chat](https://akshatnaruka.github.io/barkcli/features/real-local-agent-chat)** | Ask or build with the Claude Code, Codex or OpenCode CLI you already pay for — in the app or with `barkcli chat`. Ask turns are read-only and stream text and tool calls; Build turns run in an isolated worktree behind your tests. |
| **[Quick open & command runner](https://akshatnaruka.github.io/barkcli/features/quick-open)** | ⌘P opens any file in the project with a syntax-highlighted preview; ⌘⇧R runs your tests, builds and git commands in the project root and streams the output as it runs. |
| **[Automations](https://akshatnaruka.github.io/barkcli/features/automations)** | Schedule agent runs on an interval or a cron expression. Each due intent runs the normal loop — worktree, test gate, merge train — and its last result is recorded. |
| **[Mind](https://akshatnaruka.github.io/barkcli/features/mind)** | A compiled snapshot of your project: health score, blockers, stale work, repository problems and next actions, in the CLI and the web dashboard. |
| **[Skills & Ecosystem Tools](https://akshatnaruka.github.io/barkcli/features/skills)** | Install skill playbooks from any git repo with their revision and sha256 pinned in skills.lock. A pinned skill that changes after install is refused, not loaded. |
| **[Board + Traceability](https://akshatnaruka.github.io/barkcli/features/board-traceability)** | Cards live in YAML .board files committed with your code. Link a card to a spec, link requirements to code and tests, and see the chain with `barkcli spec trace`. |
| **[Agent Queue](https://akshatnaruka.github.io/barkcli/features/agent-queue)** | Tasks go to OpenCode, Claude Code, Codex, a script or a human. Claim with a lease, work in a worktree, and complete only when the project's tests pass. |
| **[Memory](https://akshatnaruka.github.io/barkcli/features/memory)** | Four-tier local project memory with hybrid BM25 + TF-IDF search, plus a capped, provenance-tracked core memory for the native agent. Local by default. |
| **[Codebase Brain (3D)](https://akshatnaruka.github.io/barkcli/features/codebase-brain)** | A knowledge graph of your repository: packages discovered from Cargo workspaces, npm/pnpm workspaces and Python packages, with the commit they were found at. Browse it in 2D and 3D. |
| **[Continuous Releases](https://akshatnaruka.github.io/barkcli/features/continuous-releases)** | Every merge to master cuts a release: the version is bumped and tagged, binaries and the Mac app are built and published, and the installer is tested against the published release. |
| **[Interactive Threads & Timeline](https://akshatnaruka.github.io/barkcli/features/interactive-threads)** | Each card is a thread: your prompts, the agent's replies and every run, stored locally. A dashed timeline on the left marks each turn; hover one to see its status, duration, diff stats and files changed. |
| **[Inbuilt Web Browser](https://akshatnaruka.github.io/barkcli/features/inbuilt-browser)** | A browser surface inside Bark for your local dev servers and any web page, next to the agent's diff and terminal. It lists the dev servers running on common ports so you can open one with a click. |
| **[Modern Delivery Analytics](https://akshatnaruka.github.io/barkcli/features/modern-analytics)** | See what got delivered: cards and effort per column, a priority breakdown, and a terminal report with completion rate and delivered effort for any time window. |
| **[Worktree Cleanup](https://akshatnaruka.github.io/barkcli/features/worktree-cleanup)** | Every agent checkout with its size on disk, merge state, and age in Settings → Worktrees. Merged and stale checkouts are removed only after a confirmation that names each worktree and the space it frees. |
| ❓ **In-Thread Questions** | Agents ask structured questions (options, multi-select, a recommended pick, plus "type your own answer") and request missing credentials without leaving the conversation. Answers resume the same turn; secrets go to local settings, never into the thread or the model. |
| ⚙️ **Settings That Apply** | Every Settings pane changes real behavior: providers are connected and verified before threads can use them, API keys and custom env vars are injected into every agent process and shell, the shell powers the embedded terminal, and your default agent/model seeds new threads. Stored in `~/.bark/settings.json`. |
| 🎯 **Live Steering (Claude Code)** | Claude Code runs start with a stream-json stdin, so guidance sent mid-run (`POST /api/runs/{id}/steer`) reaches the agent while it works; the run still finishes on its own once every message is answered. Codex and OpenCode runs are one-shot and answer `delivered: false` instead of pretending. |
| 🛡 **Deterministic Trust Layer** | `barkcli guard` pre-merge security scan (secrets, dangerous patterns, missing tests) + hash-chained SHA-256 receipts (`barkcli receipt show`, unsigned) recording who built what and what passed. |
| 🤖 **Autonomous Autopilot Loop** | `barkcli run "<intent>" --agents 3 --yes` — parallel agents in isolated git worktrees, your project's tests as the gate, and an atomic merge train for passing branches. |
| ⚡ **Living Context Engine** | Self-healing, lean `project_context.md` (rules, active work, specs — no auto-generated repo overview, which studies found adds cost without helping) auto-maintained by `barkcli context digest`, wired into every agent's own file — `CLAUDE.md`, `AGENTS.md`, Cursor rules, Copilot, Gemini, Windsurf, Cline, Zed — with one idempotent managed block. |
| 🛠 **MCP Server (101 Tools)** | First-class JSON-RPC 2.0 server for Claude Code, OpenCode, Codex, and Cursor covering boards, cards, tasks, memory, specs, and orchestration. |
| 💻 **Native macOS Desktop App** | Tauri v2 desktop application (`Bark.app`) packaging the web UI with native macOS menubar, window controls, and automated background update checks on release. |
| ⏱ **Timeline & Rollback** | Checkpoints, undo, diff, blame, validate, doctor. Your board, completely version-controlled with zero cloud lock-in. |

---

## Interactive Threads & Live Surfaces

> **Never lose track of agent decisions, tool invocations, or running servers.**

Bark includes a built-in multi-surface workbench directly within the desktop and browser interfaces:

- **Left-Rail Execution Timeline Scrubber**: An interactive vertical dashed line tracks each turn of a thread run. Hovering a notch shows that turn's prompt, status, files changed and diff stats.
- **Inbuilt Web Browser**: A browser surface for local dev servers (loaded directly) and external pages (through a sandboxed local proxy), with back/forward history and a start page that lists dev servers running on common ports.
- **Surface Launcher**: "Open a surface" with letter keys, also inside the + menu:
  - `B` Browser · `T` Terminal · `F` Files · `D` Diff · `P` Plan · `E` Evidence · `K` Checks · `M` Device preview
- **Quick open & command runner**: ⌘P file search with a syntax-highlighted preview; ⌘⇧R runs project commands and streams their output, with `path:line` links that open your editor.
- **Tabbed Surface Management**: Open multiple surfaces as independent tabs with clean close buttons, persistence across workspace changes, and seamless switching without closing background jobs.
- **Questions in the Thread, Not a Modal**: When an agent is blocked it ends its turn with a structured block that Bark lifts out of the reply and renders as a dock above the composer — one tab per question, numbered options in the agent's recommended order, multi-select when several apply, an automatic "type your own answer", and a credential form for keys the agent is missing. Skipping keeps the question in the log; answering appends an immutable `answer` event and resumes the agent with the same provider session. Nothing is lost if the app closes while a question is open.

---

## Delivery Analytics

- **Column chart**: cards and effort points per column, with All / Cards / Effort views.
- **Priority donut**: every priority on the board (critical, high, custom ones), in theme colors.
- **`barkcli report [since]`**: cards completed in a window (`7d`, `2w`, a date), delivered effort and completion rate; `--json` for scripts; `--sprint <name>` for a burndown.

---

## Trust layer

> **Agents write code. barkcli proves it.**

The bottleneck is no longer writing the diff — it is trusting it. Three commands close that gap without a cloud service or an LLM in the decision path:

```bash
barkcli guard                 # deterministic pre-merge scan (secrets, deps, tests, danger)
barkcli receipt show <card>   # what shipped, who wrote it, what passed, and a SHA-256
barkcli review next           # the riskiest card waiting for review
```

`barkcli guard` checks the diff for hardcoded secrets, undeclared or suspicious dependencies, lockfile drift, dangerous patterns (`eval`, `shell=True`, raw SQL), debug leftovers, missing tests, and oversized diffs. It is **advisory by default**; set `"guard": { "block": true }` in `.board/config.json` to make errors block a merge. It also runs standalone in any git repo.

Every merge through `barkcli run` writes a **receipt** to `.board/receipts/`: the intent, agent, branch and head SHA, diff stats, gate verdict, guard findings, review counts, a confidence level with reasons, and a content hash. `barkcli receipt verify` recomputes the hash and checks whether the branch moved — so a receipt can be audited later, on another machine, without trusting the agent that produced it. Receipts are local-first in v1; `receipt show` renders Markdown for sharing.

`barkcli review queue` ranks cards in review by risk — security-sensitive paths, complexity, missing tests, churn, public API changes, and size — and `review next` picks the one to open first. The web app has the same surfaces: a **Receipt** tab in the workbench and a **Review queue** panel on the board.

---

## Collective memory

> **Git isn't just version control for code — it's memory for autonomous agents.**

Inspired by NVIDIA's *Agora* (arXiv:2609.18094), barkcli records every run as an
immutable node in a contribution DAG:

- **Parent edges** show what each claim builds on.
- **Independent reproduction** is a first-class action; self-verification is rejected.
- **Evidence scores** grow from reproductions and reuse by other agents.
- **Neglected branches** and **contested claims** are surfaced automatically.
- **UCB recommendations** balance refining the leader with exploring the long tail.
- **MCP tools** let Claude Code, OpenCode, and Cursor publish, link, and verify contributions.

The graph is always on and rebuildable from `.board/runs/`. Old runs load as flat
result nodes.

---

## Screenshots

| **Mind — the compiled project snapshot** | **Board — the work, with spec traceability** |
|:---:|:---:|
| ![](.github/assets/mind-dark.png) | ![](.github/assets/board-light.png) |

| **Brain — the memory knowledge graph** | **Calendar — deadline-first** |
|:---:|:---:|
| ![](.github/assets/brain-dark.png) | ![](.github/assets/calendar-light.png) |

Try it live without installing — [**the Web demo**](https://akshatnaruka.github.io/barkcli/app/) runs the full interface on demo data (every interaction works), or [**watch a recorded 3-agent run**](https://akshatnaruka.github.io/barkcli/app/?run=replay#/mind) in the real Mind view — live agent rows, gate verdicts, and the merge train.

---

## Install

One Rust binary contains the CLI, TUI, web server, MCP/ACP server, and every optional subsystem. The release binary is kept under **15 MiB** by the verified release profile (all features, `panic="unwind"`, debug info in a separate dSYM/PDB); `bash scripts/check_binary_size.sh` enforces the budget. A typical release archive is ~6 MB compressed. Source: [size design](docs/superpowers/specs/2026-12-09-lightweight-release-profile-design.md).

### One-liner (macOS & Linux)

```bash
curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh
```

### Cargo

```bash
cargo install barkcli
```

### Remote / mobile access

Bark is local-first. To reach it from a phone or another machine on your LAN:

```bash
barkcli serve --host 0.0.0.0 --open
```

Every bind requires an access token: pass `--token`, or barkcli generates one
and writes it (with the port) to `.board/server-token` in mode 0600. Open
`/?token=<token>` once on the other device to exchange it for an HttpOnly
session cookie; API clients send `Authorization: Bearer <token>`. The token is
never printed to terminal output. The web UI is responsive and the native
notifications keep you posted when an agent finishes.

### macOS app (Bark)

Bark ships as a native macOS app with the same UI and the same local server.

```bash
curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install-app.sh | sh
```

The script downloads `Bark-macOS.tar.gz` (Apple silicon; falls back to `Bark.dmg`),
installs it to `/Applications/Bark.app`, and clears the Gatekeeper quarantine
flag from the ad-hoc signed (not notarized) build. You can also grab `Bark.dmg` directly from the
[Releases page](https://github.com/AkshatNaruka/barkcli/releases) and run:

```bash
xattr -dr com.apple.quarantine /Applications/Bark.app
```

### Binary releases (CLI only)

Download prebuilt binaries for macOS (Intel + Apple silicon) and Linux (x86_64, aarch64) from the [Releases page](https://github.com/AkshatNaruka/barkcli/releases). Every release includes a `SHA256SUMS` file.

---

## Quick Start

### 1. Zero to Autonomous Merge in 60 Seconds

```bash
# 1. Initialize in any Git repo (sets up .board/, config, and context engine)
barkcli init

# 2. Prime the living context file (reads code, architecture, and git facts)
barkcli context prime

# 3. Autonomous run: high-level intent -> worktrees -> test gates -> merge train
barkcli run "Add JWT auth with rate limiting and Argon2 password hashing" --agents 3 --yes
```

### 2. Interactive Management (Web, Desktop & Terminal)

```bash
# Launch browser app with live-reload WebSocket
barkcli serve --open

# Or launch as background daemon
barkcli serve --daemon

# Launch terminal TUI
barkcli tui
```

### 3. Everyday Developer CLI Workflow

```bash
barkcli add "Fix login bug" -p high -l auth
barkcli list
barkcli move fix-login-bug doing
barkcli guard                        # Deterministic security & test gate check
barkcli receipt show fix-login-bug   # Hash-chained execution receipt
barkcli done fix-login-bug
```

That's it. Your tasks are plain YAML `*.board` files at the repo root — commit them like code (`.board/` runtime state is gitignored); zero external cloud lock-in.

---

## The Autopilot Loop

```
You (intent)  →  barkcli (plan)  →  Agent (work)  →  barkcli (review)  →  You (merge)
     ←──────────────  memory, specs, context persist across runs  ──────────────→
```

1. **Intake** — describe what you want in plain language. `barkcli intake "Add OAuth login"`.
2. **Plan** — pick Plan mode in a thread and the agent researches the checkout read-only (files, tests, conventions), then proposes a grounded step-by-step plan with findings and risks. Approve and Run executes exactly that approved plan; Request Changes sends it back for another research pass. `barkcli plan <card>` does the same from the CLI.
3. **Dispatch** — scoped packets (with file context + skills) go to agents. `barkcli dispatch`.
4. **Review** — completed work is validated before it lands. `barkcli review`.
5. **Merge** — you merge when review passes.

Read the full [Autopilot guide](https://akshatnaruka.github.io/barkcli/docs/autopilot).

### Or: one prompt to merged code

```bash
barkcli run "ship the settings redesign" --agents 3 --yes
```

![barkcli run --agents 3 — live Orchestrate view](.github/assets/run-agents-demo.gif)

The autonomy loop plans the intent into tasks, spawns up to N agents into isolated
worktrees, watches each transcript, and runs **your project's own tests** as the
acceptance gate:

- **Done means the gate passed in the worktree** — never that the agent said so. A
  crashed agent with no changes and a no-op gate still fails.
- Gate-passing branches ride a **merge train** in finish order; a conflicted branch
  re-queues and re-runs **solo** once the pool drains, against a frozen main — merges
  converge instead of thrashing.
- Every verdict is recorded in the run report (`parallel`, `workers_peak`,
  `merged_branches`) and in cross-session memory, so the next run doesn't repeat
  the last one's mistakes.
- **Attempts are metered.** Token counts and cost are parsed from the agent's
  stream (Claude `usage` / `total_cost_usd`, Codex `turn.completed.usage`),
  written to `usage.json` beside the transcript, and rolled up into
  `barkcli run --json` — so "cheaper per merged change" is a measurable
  question, not a vibe.
- **Context is assembled, not dumped.** Each attempt gets a budgeted packet
  (8k tokens by default): managed policy → `project_context.md` → `AGENTS.md`
  ancestors → `.board/rules` → subtree rules, with the top skill inline and the
  rest as an index. The task, its acceptance criteria and the retry verdict are
  never trimmed, and every packet writes a reproducible `context.json`.
- **Retries start clean.** A checkpoint tag before each attempt means a retry
  resets to the attempt-1 state instead of inheriting the failed attempt's
  half-applied edits.
- **Policy is config.** Hooks fire at six lifecycle events
  (`attempt.start`, `pre_spawn`, `post_agent`, `post_gate`, `pre_merge`,
  `attempt.end`); exit `2` vetoes a merge without a Rust patch. Backend
  permission flags are derived from the same `harness` block.
- **A second agent reviews the diff.** With `harness.verify.enabled`, a verifier
  with a fresh context checks the change against the acceptance criteria before
  the merge. Its verdict is recorded on the contribution graph under its own
  identity (self-verification is rejected), and a `FAIL` re-queues the task with
  the reviewer's reason.
- **One history for CLI and web.** Every attempt writes the same
  `RunRecord` the app lists in `.board/runs/` — provider, branch, base/head
  SHAs, packet id, gate verification, diff stats, spend and outcome — so a
  terminal run shows up in Review, Usage and the contribution graph.
- **Spend is capped and priced.** `harness.budget.max_run_usd` stops new
  dispatches at the ceiling, and the report prints cost per merged change for
  the run and per provider from recorded history.
- **The harness is tested like a product.** `cargo test --test harness_eval`
  drives scripted-backend scenarios (merge, retry with verdict, no-op gate,
  verifier veto, budget stop, hook veto, code-index evidence, packet trimming)
  in CI.
- **The packet points at the right code.** If
  [LeanToken](https://github.com/morluto/leantoken) is installed, each attempt's
  prompt gains a small `## Relevant code` section listing the ranges the index
  ranked for that task — inside its own token budget, filtered through an artifact
  blacklist (no `.board` files or session logs leak into evidence), dropped like any
  other optional layer, and silent when the tool is absent.

Watch it live in the web app's Orchestrate view (`/api/run/live`), or read
[the command reference](https://akshatnaruka.github.io/barkcli/docs/commands/run).

---

## CLI Reference

```text
Project commands
  barkcli init                  Initialize .board/ + config + git hooks
  barkcli create <name>         Create a board
  barkcli list / ls             Table of all boards
  barkcli status                Cross-board column summary
  barkcli validate              Validate all .board files
  barkcli doctor                Validate + auto-fix
  barkcli export <name> <fmt>   Export board (yaml/json)
  barkcli import <name> [file]  Import board
  barkcli today                 Agenda: overdue / today / next 7 days
  barkcli calendar [YYYY-MM]    ASCII month calendar

Evaluation (Phase 0 eval foundation)
  barkcli eval run              Replay 30 frozen Rust/TS RunRecord tasks, 3 seeds
                                --tasks N --seeds N --json --matrix
                                Flags: BARK_CONTEXT_MODE=auto|human|off,
                                BARK_MCP_PROFILE=flat|planner|coder|evaluator,
                                BARK_EVAL_MATRIX=1
  barkcli eval race|meta        Fail-only racing / offline meta-harness
  barkcli eval optimize ...     Karpathy-style metric ratchet (results.tsv)
  barkcli eval refine snapshot  Snapshot mutable harness state
  barkcli eval export --run-id ID --format verifiers|lego-rl
  barkcli verify-gate oracle pin|check | contract init | lint <files>
  barkcli sandbox policy show|init | hook check <cmd> | argv <cmd>
  barkcli acp                    ACP stdio server driving the native agent (register in an ACP client)
  barkcli config dump --origin   Show resolved config with the layer each value came from
  barkcli agent run "<task>"     Native agent, headless (DeepSeek default, OS-sandboxed)
  barkcli agent export --session ID   Print a native session as JSON
  barkcli claims acquire|release|plan|verify
  barkcli graph index|search|traverse|slice|mask|memory retrieve
  barkcli eval --help           Full flag reference

Card operations (board-agnostic; legacy `barkcli <board> <cmd>` also works)
  barkcli add <title>           -d, -p, -l, -a, --column, --due, --effort
  barkcli list                  -c, -p, -l filters
  barkcli show <id>             View task details
  barkcli move <id> <column>    Move task
  barkcli done <id>             Mark as done
  barkcli update <id>           -t, -d, -p, -l, -a, -c, --due
  barkcli remove <id>           Delete task
  barkcli link <id> <target>    --as parent|child|related|blocked-by
  barkcli tree                  Parent → child hierarchy

Management layer
  barkcli intake "<text>"       Classify intent → card + spec
  barkcli plan <card>           Spec + decomposition
  barkcli dispatch              Run orchestration cycle
  barkcli run "<intent>"        Autonomous loop: --agents N, --yes, --offline,
                                --test-cmd, --max-attempts, --dry-run
  barkcli review [--all]        Validate completed work
  barkcli mind sync|show        Project health snapshot
  barkcli skills install|lock|publish   Registry skills pinned in skills.lock
  barkcli memory add|search     Four-tier memory

Workflow & reporting commands
  barkcli ai "<prompt>"         AI task breakdown
  barkcli report                Weekly report
  barkcli changelog             Release notes
  barkcli stats                 Velocity
  barkcli sync --push/--pull    GitHub sync
```

Full reference: [docs/COMMANDS.md](docs/COMMANDS.md) · [Online](https://akshatnaruka.github.io/barkcli/docs/commands)

---

## AI Agent Integration

barkcli is an MCP server. Point any MCP-compatible agent at it:

```bash
barkcli mcp
```

**Claude Code** — add to `.claude/settings.json`:

```json
{
  "mcpServers": {
    "barkcli": { "command": "barkcli", "args": ["mcp"] }
  }
}
```

**OpenCode** — add to `.opencode/config.json`; **Cursor** — `.cursor/mcp.json`, same shape.

The 101 tools cover boards, cards, tasks, agents, memory, specs, sessions, orchestration, code search, autopilot, and the trust layer. Agents can read task context, claim work, update progress, and run cycles — all inside your repo.

- [Integration hub](https://akshatnaruka.github.io/barkcli/integrations)
- [AI agent setup guide](https://akshatnaruka.github.io/barkcli/guides/ai-agent-setup)
- [AI agent prompt](docs/content/AI_AGENT_PROMPT.md) — paste into your coding agent
- [MCP agents guide](docs/content/MCP_AGENTS.md)

---

## Interfaces

| Interface | Command | What it is |
|---|---|---|
| **CLI** | `barkcli <cmd>` | Full-featured CLI for scripts and automation |
| **Terminal UI** | `barkcli tui` | Ratatui board with vim navigation (tabs for agents/orchestrate) |
| **Web App** | `barkcli serve --open` | Browser UI on `:4321` — Mind, Board, Specs, Calendar, Reports, Agents, Memory, Timeline |
| **macOS App** | `bash desktop/scripts/build-macos-app.sh` | Native window around the same web UI, with the server and assets bundled |
| **VS Code** | `barkcli vscode-install` | Custom Editor for `.board` files |
| **MCP** | `barkcli mcp` | JSON-RPC 2.0 server for AI coding agents |
| **Daemon** | `barkcli serve --daemon` | Background server with live-reload WebSocket |

### macOS app

`Bark.app` is a thin Tauri shell around the same seven-surface web UI. It starts
the bundled `barkcli` sidecar on a private loopback port and is built from the
same `web/dist` the browser gets — there is no second frontend.

```bash
bash desktop/scripts/build-macos-app.sh
open desktop/target/release/bundle/macos/Bark.app
```

The build verifies that the bundled sidecar and web assets match the workspace,
and the smoke test exercises the Trust Layer and AI routes. See
[desktop/README.md](desktop/README.md) for details.

---

## Documentation

| Guide | Description | Local Link | Online Docs |
|---|---|:---:|:---:|
| **Autopilot** | The intent → plan → worktree → test gate → merge train loop | [Autopilot](docs/content/USAGE_MANUAL.md#the-autopilot-loop) | [Web Guide](https://akshatnaruka.github.io/barkcli/docs/autopilot) |
| **Getting Started** | Fast-path installation and first project bootstrap | [GETTING_STARTED.md](docs/content/GETTING_STARTED.md) | [Web Guide](https://akshatnaruka.github.io/barkcli/docs/getting-started) |
| **Usage Manual** | Comprehensive how-to manual for all core features | [USAGE_MANUAL.md](docs/content/USAGE_MANUAL.md) | [Web Guide](https://akshatnaruka.github.io/barkcli/docs) |
| **CLI Commands** | Exhaustive reference for all CLI commands and flags | [COMMANDS.md](docs/content/COMMANDS.md) | [Commands Reference](https://akshatnaruka.github.io/barkcli/docs/commands) |
| **Interfaces Guide** | Setup & usage for CLI, TUI, Web App, Desktop, and VS Code | [INTERFACES.md](docs/content/INTERFACES.md) | [Interfaces Hub](https://akshatnaruka.github.io/barkcli/interfaces) |
| **Web App & Surfaces** | Browser UI, interactive threads, inbuilt browser, and shortcuts | [WEB_APP_GUIDE.md](docs/content/WEB_APP_GUIDE.md) | [Web App Preview](https://akshatnaruka.github.io/barkcli/app/) |
| **AI Agent Prompt** | Copy-paste system instructions to teach agents barkcli | [AI_AGENT_PROMPT.md](docs/content/AI_AGENT_PROMPT.md) | [AI Agent Setup](https://akshatnaruka.github.io/barkcli/guides/ai-agent-setup) |
| **MCP Integration** | Model Context Protocol server configuration (101 tools) | [MCP_AGENTS.md](docs/content/MCP_AGENTS.md) | [MCP Reference](https://akshatnaruka.github.io/barkcli/integrations) |
| **Codebase Brain** | Repository structural graph & architectural invariants | [BRAIN.md](docs/content/BRAIN.md) | [Brain Docs](https://akshatnaruka.github.io/barkcli/docs) |
| **Code Context** | Linking cards to AST symbols and tracking code changes | [CONTEXT.md](docs/content/CONTEXT.md) | [Code Context](https://akshatnaruka.github.io/barkcli/docs/concepts/code-context) |
| **API Reference** | Full Axum REST API and WebSocket broadcast specification | [API_REFERENCE.md](docs/content/API_REFERENCE.md) | [API Docs](https://akshatnaruka.github.io/barkcli/docs) |
| **Terminal TUI** | Ratatui terminal dashboard navigation and hotkeys | [TUI.md](docs/content/TUI.md) | [TUI Reference](https://akshatnaruka.github.io/barkcli/docs) |
| **Advanced Features** | Checkpoints, undo, sprints, and hook automations | [ADVANCED.md](docs/content/ADVANCED.md) | [Advanced Docs](https://akshatnaruka.github.io/barkcli/docs) |
| **Version History** | Evolutionary changelog and milestone tracking | [HISTORY.md](docs/content/HISTORY.md) | [Releases](https://github.com/AkshatNaruka/barkcli/releases) |

---

## Benchmarks & Comparisons

**Context benchmark:** a cold agent session costs ~29,400 tokens of listing, searching
and reading before the first edit on this repo; one read of the auto-maintained
`project_context.md` is ~515. That's **57.1×** less context at `339f66a` — a
deterministic proxy, re-runnable on any repo:

```bash
barkcli context benchmark --json
```

Try it interactively (paste your own output) at
[akshatnaruka.github.io/barkcli/benchmark](https://akshatnaruka.github.io/barkcli/benchmark).

| vs | Read the take |
|---|---|
| [Linear](https://akshatnaruka.github.io/barkcli/compare/linear) | Repo-native vs cloud-first |
| [Jira](https://akshatnaruka.github.io/barkcli/compare/jira) | Simple vs enterprise |
| [Trello](https://akshatnaruka.github.io/barkcli/compare/trello) | Code vs cloud |
| [Notion](https://akshatnaruka.github.io/barkcli/compare/notion) | Tasks vs everything |
| [GitHub Projects](https://akshatnaruka.github.io/barkcli/compare/github-projects) | Local vs platform |

The short version: if you want tasks in your repo, offline-ready, with AI agents as first-class workers — barkcli. If you need a mega-platform or enterprise compliance, keep the SaaS tool alongside.

---

## Architecture

```text
barkcli/
├── barkcli-core/       # Library: models, storage, commands, memory, agent, autopilot
├── barkcli-kernel/     # Kernel: event log, projections, bus, cancellation, tool pipeline, config
├── barkcli-runtime/    # Native agent: providers, tools, OS sandbox, turn/step loop
├── barkcli-cli/        # Binary: pro commands, TUI/serve dispatch, listener
├── barkcli-tui/        # Ratatui terminal board (feature-flagged)
├── barkcli-server/     # Axum web server + WebSocket live reload
├── web/                # React + Vite web frontend
├── desktop/            # Tauri macOS app: same UI, bundled server/assets
├── vscode-extension/   # VS Code Custom Editor extension
├── landing-next/       # Next.js landing page + docs + llms.txt
└── docs/               # Documentation
```

**Storage model:** boards are `*.board` YAML files (committed); internal metadata lives in `.board/` (gitignored, auto-added). Git is the sync layer — push, pull, branch, merge; your board travels with your code.

---

## Development

```bash
git clone https://github.com/AkshatNaruka/barkcli.git
cd barkcli
cargo build --release
cargo test
```

For the web app + landing:

```bash
cd web && npm install && npm run dev       # web UI (served by `barkcli serve`)
cd landing-next && npm install && npm run build   # marketing + docs site
```

Contributions welcome — see [CONTRIBUTING](#contributing).

---

## Roadmap

- [x] Multi-agent fleet improvements (worktrees, leases, dispatcher v2)
- [x] Skills registry + starter templates (`barkcli skills install`, `templates/`)
- [ ] Web intent UI + interactive init polish
- [ ] WebMCP / OKF agent-readiness layer
- [ ] Plugins / hooks ecosystem

Track live work on [GitHub Projects](https://github.com/AkshatNaruka/barkcli/projects) — or just `barkcli` it.

---

## Contributing

barkcli is open source (MIT) and welcomes contributions of all kinds — code, docs, design, ideas.

1. Fork the repo.
2. Create a feature branch (`git checkout -b feat/amazing`).
3. Commit your changes (stem from a board card if you like).
4. Open a [pull request](https://github.com/AkshatNaruka/barkcli/pulls).

Full environment setup, project layout, commit conventions, and PR guidelines live in **[CONTRIBUTING.md](CONTRIBUTING.md)** — and if you're new, start with a [good first issue](https://github.com/AkshatNaruka/barkcli/labels/good%20first%20issue).

**Not ready to code?** You can still help: star the repo, report [issues](https://github.com/AkshatNaruka/barkcli/issues), answer [discussions](https://github.com/AkshatNaruka/barkcli/discussions), or improve [docs](https://akshatnaruka.github.io/barkcli/docs).

---

## Community

- **Docs & Web App**: <https://akshatnaruka.github.io/barkcli>
- **Discussions**: <https://github.com/AkshatNaruka/barkcli/discussions>
- **Issues**: <https://github.com/AkshatNaruka/barkcli/issues>
- **X / Twitter**: [@probiex007](https://x.com/probiex007)
- **Maintainer**: [Akshat Naruka](https://github.com/AkshatNaruka)
- **Conduct**: read the [Code of Conduct](CODE_OF_CONDUCT.md) before participating
- **Security**: report vulnerabilities privately via [SECURITY.md](SECURITY.md) — never as a public issue

---

## License

[MIT](LICENSE) © 2026 [Akshat Naruka](https://github.com/AkshatNaruka). Free to use, modify, and distribute. No cloud, no accounts, no lock-in — every commit is yours.

---

## Star History

<a href="https://www.star-history.com/#AkshatNaruka/barkcli&Date">
 <picture>
   <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=AkshatNaruka/barkcli&type=Date&theme=dark" />
   <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=AkshatNaruka/barkcli&type=Date" />
   <img alt="Star History Chart" src="https://api.star-history.com/svg?repos=AkshatNaruka/barkcli&type=Date" />
 </picture>
</a>
