# barkcli — The management layer for AI agents

> Open source (MIT). Build from source with `cargo build && cargo test`.

`barkcli` is **the management layer for AI agents**: humans write intent, agents
propose plans, each agent works in an isolated git worktree, the project's tests
are the acceptance gate, and only passing branches merge. It ships as a CLI,
terminal UI, web app, and VS Code extension.

## Positioning — non-negotiable

barkcli is **the management layer for AI agents**. Never describe it as a
"git-native Kanban board", "project board", "task tracker", or "project
management tool" — not in README/docs/landing copy, commit messages, demos, or
agent output. The board is a feature; the product is the management layer
(intent → plan → worktree → gate → merge).

Use this line when you need one sentence:

> barkcli is the management layer for AI agents — intent in, plans out, isolated
> worktrees, tests as the gate, and a merge train for whatever passes.


## Repository layout

```
project/
├── .board/              # Internal metadata (gitignored, auto-added)
├── *.board              # User-facing YAML board files (committed)
├── barkcli-core/        # Library: models, storage, commands (src/)
├── barkcli-kernel/      # Kernel: event log, projections, bus, cancellation, tool pipeline, config
├── barkcli-runtime/     # Native agent: providers, tools, OS sandbox, turn/step loop (`barkcli agent run`)
├── barkcli-cli/         # Binary: pro commands, TUI/serve dispatch
├── barkcli-tui/         # ratatui terminal board
├── barkcli-server/      # axum browser server: lib.rs = router assembly; routes/<domain>.rs
│                        #   handlers; auth.rs, state.rs, error.rs, background.rs; tests.rs
│                        #   (route_table_snapshot pins all routes — update it deliberately)
├── web/                 # React + Vite web frontend
├── desktop/             # macOS desktop app (Tauri v2 + web SPA, official non-Swift desktop app)
├── barkcli-ios/         # ARCHIVED/FROZEN Swift prototype (DO NOT TOUCH OR DEVELOP)
├── vscode-extension/    # VS Code Custom Editor extension
├── landing-next/        # Next.js marketing site
└── docs/                # Fumadocs docs site (content/docs/**/*.mdx) + flat
                         # agent/CLI reference set served in-app (content/*.md)
```

## macOS App Development Rule (STRICT)

- **The ONLY official macOS desktop app is the non-Swift app (`desktop/` + `web/`)**:
  - `desktop/` is a lightweight Tauri v2 shell packaging `web/` with native macOS window controls and menu integration, backed by `barkcli serve --app`.
  - All desktop features, UI improvements, and agent workflows MUST target `desktop/` and `web/`.
- **`barkcli-ios/` is ARCHIVED and FROZEN**:
  - Do NOT modify, build, or upgrade any code in `barkcli-ios/`.
  - Do NOT launch `build/Barkcli.app`.
  - All AI agents by default work on the non-Swift Mac app.
- **Auto-Update Local macOS App on Commit (MANDATORY FOR AGENTS)**:
  - Whenever changes are made to the UI (`web/`), desktop wrapper (`desktop/`), or app-serving components (`barkcli-server/`, `barkcli-cli/`, `barkcli-core/`), the local macOS app (`/Applications/Bark.app`) MUST be updated with the latest changes once committed.
  - The repository includes a post-commit hook (`scripts/post_commit_update_app.sh` installed into `.git/hooks/post-commit` via `bash scripts/install-hooks.sh` or `npm run app:install-hooks`) that automatically rebuilds, deploys, and verifies `/Applications/Bark.app` upon commit when app-related files change.
  - Agents committing app changes must ensure this deployment step runs and succeeds (either automatically via the post-commit hook or explicitly via `bash scripts/deploy_mac_app.sh` / `npm run app:update`).
  - To bypass the auto-update during fast rebase or non-app commits, set `BARK_NO_AUTO_UPDATE=1`.
  - For hands-on testing, run `bash scripts/verify_local_app.sh` after a change: it rebuilds/deploys `/Applications/Bark.app`, waits for the daemon, pings `/api/ping`, and smoke-tests the MCP server (`initialize`, `tools/list`, `health`). Use `--no-deploy` to test an already-running app. barkcli's MCP server is registered with this workspace as `barkcli` (`<repo>/target/release/barkcli mcp`); call its tools for end-to-end checks instead of only reading files.
  - **Size budget:** the release CLI binary must stay under **15 MiB**. Run `bash scripts/check_binary_size.sh`; CI enforces the same gate. The release profile in `Cargo.toml` keeps all features and `panic="unwind"`, with debug info externalized to dSYM/PDB. `opt-level="s"`, fat LTO, codegen-units=1 (dependencies build with `opt-level="z"`; barkcli's own crates stay `"s"`, measured 14.21 MiB). Release builds take ~3 min; dev/test profiles are unchanged. For local disk cleanup only, `cargo clean` removes the large build cache (not shipped; design: `docs/superpowers/specs/2026-12-09-lightweight-release-profile-design.md`).

## Documentation, README & Public Website Rule (MANDATORY FOR AGENTS)

- **Keep `README.md` Top-Tier, Highly Useful & Synchronized**:
  - Whenever introducing new features, UI surfaces, commands, or architectural capabilities, `README.md` MUST be kept up-to-date, comprehensive, and absurdly useful.
  - Showcase all key capabilities: Interactive Threads (with left-rail timeline scrubber), Inbuilt Web Browser, Floating Surface Launcher, 3D Orbit / 2D Flow Memory Graph, Modern T3-Style Analytics, Native Desktop App (Tauri v2 + background auto-updates), Living Context (`project_context.md`), and the Deterministic Trust Layer (`guard` + receipts).
  - All documentation links in `README.md` MUST point to real, verified files in `docs/content/*.md` (or `docs/*.md`) and active live documentation URLs. No broken or dead links.
  - Maintain a clean, copy-pasteable Quick Start, architecture diagram, tech stack overview, and complete CLI & interface reference tables so users and new agents immediately get everything needed.

- **Keep the Public Marketing Website (`landing-next/`) Synchronized**:
  - The live website deployed to GitHub Pages (`akshatnaruka.github.io/barkcli`) MUST reflect current capabilities and flex new features so visitors never see stale or missing information.
  - When introducing or upgrading features to flex (e.g., interactive Threads, Inbuilt Browser, modern analytics charts, 3D Orbit graph), add/update feature entries in `landing-next/src/lib/features.ts` and feature showcases in `landing-next/src/app/page.tsx`.
  - Always verify that the static export succeeds cleanly (`npm --prefix landing-next run build`).

- **Living Context & Documentation Integrity**:
  - Keep `project_context.md` fresh via `barkcli context digest`.
  - Maintain doc parity between `docs/content/*.md`, in-app references, and website guides.

## Quick Start for AI Agents

### 1. Start the Web App (recommended)

```bash
# Auto-init + start server (opens browser)
barkcli serve --open

# Start as background daemon
barkcli serve --daemon

# Check daemon status
barkcli serve --status

# Stop daemon
barkcli serve --stop
```

The web app runs on `http://localhost:4321` and provides full board management via browser.

### 2. Use the CLI directly

```bash
barkcli init                          # Set up .board/ directory
barkcli create my-board               # Create a board
barkcli my-board add "Fix login bug"  # Add a card
barkcli my-board list                 # List cards
barkcli my-board move <id> doing      # Move card to column
barkcli my-board done <id>            # Mark as done
```

### 2b. Living context file (project_context.md)

`project_context.md` at the repo root is the central, auto-maintained project
context — read it FIRST instead of re-exploring the codebase every session:

```bash
barkcli context prime       # one-shot bootstrap (scan + generate + wire agents)
barkcli context digest      # regenerate after work; auto-runs after `session log`
barkcli context digest --polish  # one facts-only LLM pass to rewrite the Brief (opt-in)
barkcli context benchmark   # cold-start vs context-file token comparison (first-party numbers)
barkcli context wire        # refresh the managed block in every agent file that exists
barkcli context wire --create  # create CLAUDE.md / AGENTS.md + any detected tool
barkcli context wire --all  # create every known agent surface
```

Agent files: `CLAUDE.md` and `GEMINI.md` get an `@project_context.md` import;
`AGENTS.md`, `.cursor/rules/barkcli.mdc`, `.github/copilot-instructions.md`,
`.windsurf/rules/barkcli.md`, `.clinerules`, and `.rules` get a read-first
pointer (Cursor/Windsurf also get their required front matter). Each file holds
one delimited `<!-- barkcli:context:start --> … :end -->` block that is
rewritten in place on every run, so re-wiring upgrades or repairs the block
without duplicating it and never touches hand-written text. `barkcli init`,
`context prime`, and the desktop onboarding wire these automatically.

- Hand-edited sections are preserved (pinned `manual="true"` automatically).
- Every block carries provenance (`src=`, staleness, updated timestamp); the
  "Verification status" footer flags drifted sections.
- No-op digests write nothing (byte-stable) — `git diff` stays clean.
- `barkcli serve` (incl. `--daemon`) self-heals the file: board mutations made
  while the server runs are reconciled within seconds, no digest needed.
- MCP tools: `context_file_get` (read whole file or one section),
  `context_digest` (refresh; `polish=true` also rewrites the Brief).

### 3. Use the MCP Server (for coding agents)

```bash
barkcli mcp    # Start MCP JSON-RPC server on stdio
```

## CLI Commands

### Project commands

| Command | Description |
|---|---|
| `barkcli init` | Create `.board/` + config.json + `.gitignore` |
| `barkcli create <name>` | Create `<name>.board` YAML |
| `barkcli list` / `ls` | Table of all boards |
| `barkcli status` | Cross-board column summary |
| `barkcli validate` | Validate all `.board` files |
| `barkcli doctor` | Validate + auto-fix |
| `barkcli config dump --origin` | Resolved layered config with the source of each value |
| `barkcli agent run "<task>"` | Run barkcli's native agent headless (DeepSeek default; sandboxed) |
| `barkcli agent export --session ID` | Print a native session's conversation as JSON |
| `barkcli export <name> [json\|yaml]` | Export board to stdout |
| `barkcli import <name> [file]` | Import board from stdin/file |
| `barkcli today` | Agenda: overdue/today/next 7 days |
| `barkcli calendar [YYYY-MM]` | ASCII month calendar |

### Board card operations

```
barkcli <name> add <title>       (-d, -p, -l, -a, --column, --due)
barkcli <name> list              (-c, -p, -l filters)
barkcli <name> show <id>
barkcli <name> move <id> <col>
barkcli <name> update <id>       (-t, -d, -p, -l, -a, -c, --due)
barkcli <name> remove <id>
barkcli <name> export [format]
barkcli <name> link <id> <target> (--as parent|child|related|blocked-by)
barkcli <name> tree              (parent->child hierarchy)
```

## Web App Features

The web app (`barkcli serve`) provides a full-featured browser interface:

### Navigation Tabs

| Tab | Description |
|-----|-------------|
| **Dashboard** | Overview with stats, sprint progress, recent activity |
| **Board** | Board with drag-and-drop (also table/list views) |
| **Calendar** | Cards by due date |
| **Reports** | Effort breakdown, priority stats, sprint burndown |
| **Code** | Symbol search, code-to-card mapping |
| **Activity** | History + session timeline |
| **Sprints** | Start/end sprints, sprint management |
| **Memory** | Cross-session knowledge, project facts |
| **Specs** | Specifications, requirements, traceability |
| **Orchestrate** | Agent registry, task queue, orchestration cycles |
| **Timeline** | Checkpoints, undo, diff, blame, validate/doctor, export |
| **Settings** | Board config, columns, import/export |

### Keyboard Shortcuts

| Shortcut | Action |
|----------|--------|
| `Cmd/Ctrl + K` | Command palette |
| `Cmd/Ctrl + Z` | Undo last change |
| `N` | New card (on Board view) |
| `?` | Show keyboard shortcuts |

### Real-time Updates

The web app uses WebSocket for live reload. All board changes are reflected instantly across browser tabs.

## Web API Reference

All endpoints require authentication when `--token` is used, except `GET /api/ping`.

### Board Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/boards` | List all board names |
| `POST` | `/api/boards/create` | Create a new board |
| `DELETE` | `/api/boards/:name` | Delete a board |
| `GET` | `/api/board?name=` | Get board YAML |
| `PUT` | `/api/board` | Save board YAML |

### Card Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/board/cards/:id/comments` | Add comment to card |

### Memory Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/memory?name=&q=&tier=&limit=` | List/search memories |
| `POST` | `/api/memory` | Add memory entry |
| `DELETE` | `/api/memory/:id` | Delete memory |
| `GET` | `/api/memory/stats` | Memory statistics |
| `POST` | `/api/memory/fact` | Add project fact |
| `GET` | `/api/memory/facts` | List project facts |

### Specs Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/specs?name=` | List specs |
| `POST` | `/api/specs` | Create spec |
| `GET` | `/api/specs/:id` | Get spec details |
| `PUT` | `/api/specs/:id` | Update spec |
| `DELETE` | `/api/specs/:id` | Delete spec |
| `POST` | `/api/specs/:id/requirements` | Add requirement |
| `PUT` | `/api/specs/:id/requirements/:req_id` | Update requirement |
| `GET` | `/api/specs/:id/trace` | Traceability view |
| `GET` | `/api/specs/coverage` | Coverage report |
| `POST` | `/api/specs/scan-stale` | Scan for stale requirements |

### Checkpoint Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/checkpoints?name=` | List checkpoints |
| `POST` | `/api/checkpoints` | Save checkpoint |
| `POST` | `/api/checkpoints/:id/restore` | Restore checkpoint |

### Undo/Diff/Blame Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `POST` | `/api/undo` | Undo last change |
| `GET` | `/api/diff?name=` | Show diff from last state |
| `GET` | `/api/blame/:card_id` | Card change history |
| `POST` | `/api/snapshot` | Save named snapshot |

### Import/Export Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/export?name=&format=` | Export board (yaml/json) |
| `POST` | `/api/import` | Import board |

### Validate/Doctor Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/validate` | Validate all boards |
| `POST` | `/api/doctor` | Auto-fix board issues |

### Management Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/tasks` | List tasks |
| `POST` | `/api/tasks` | Create task |
| `GET` | `/api/tasks/:id` | Get task |
| `PUT` | `/api/tasks/:id` | Update task |
| `DELETE` | `/api/tasks/:id` | Delete task |
| `POST` | `/api/tasks/:id/claim` | Claim task for agent |
| `POST` | `/api/tasks/:id/complete` | Complete task |
| `POST` | `/api/tasks/:id/fail` | Fail task |
| `GET` | `/api/agents` | List agents |
| `POST` | `/api/agents` | Register agent |
| `GET` | `/api/agents/:id` | Get agent |
| `DELETE` | `/api/agents/:id` | Remove agent |
| `POST` | `/api/orchestrate/cycle` | Run orchestration cycle |
| `GET` | `/api/orchestrate/status` | Orchestration status |

### Other Endpoints

| Method | Endpoint | Description |
|--------|----------|-------------|
| `GET` | `/api/history` | Operation history |
| `GET` | `/api/sessions` | Agent sessions |
| `GET` | `/api/context` | Code context |
| `POST` | `/api/context/sync` | Git-aware context refresh |
| `GET` | `/api/code?q=` | Symbol search |
| `GET` | `/api/config` | AI configuration |
| `GET` | `/api/ping` | Liveness probe — timestamp, version, uptime (public) |
| `WS` | `/ws` | WebSocket for live reload |

## Daemon Management

### Starting the Daemon

```bash
# Start in background
barkcli serve --daemon

# With options
barkcli serve --daemon --port 4321 --token mysecret

# Auto-opens browser if --open is used
barkcli serve --daemon --open
```

### Managing the Daemon

```bash
# Check if running (shows PID, port, URL + how to stop)
barkcli serve --status

# Stop gracefully (SIGTERM, then SIGKILL after 5s)
barkcli serve --stop

# Force-kill when graceful stop hangs
barkcli serve --kill

# Kill a stale server squatting on a port even with no PID file
barkcli serve --stop --port 3000   # asks first if it's not a barkcli process
barkcli serve --kill --port 3000   # force (e.g. old board server on :3000)

# Manual fallback (no barkcli needed)
lsof -tiTCP:4321 | xargs kill
lsof -tiTCP:3000 | xargs kill
```

### How It Works

1. `barkcli serve --daemon` forks a background process
2. PID is written to `.board/server.pid`, port/host to `.board/server.json`
3. The daemon watches board files for changes
4. WebSocket broadcasts live updates to connected browsers
5. `barkcli serve --stop` sends SIGTERM for graceful shutdown
6. Default port is `4321` (unique to barkcli — avoids Next.js/Vite on `:3000`)

### Auto-Init

When `barkcli serve` is run in a directory without `.board/`:
1. Creates `.board/` directory with `config.json`
2. Adds `.gitignore` for metadata files
3. Creates a default board if none exist

## Management Layer

### The autonomy loop (`barkcli run`)

```bash
# prompt → card → plan → agent spawn (worktree) → transcript watch →
# acceptance gate (project tests) → merge train → merge or re-dispatch
barkcli run "<intent>" --yes
barkcli run "<intent>" --agents 3 --yes   # parallel pool: N worktrees at once
```

- Backends: auto-detects `opencode`/`claude`/`codex`; `BARKCLI_AGENT_CMD`
  overrides with any script (prompt file at `$1` / `BARKCLI_PROMPT_FILE`).
- Completion contract: done = gate passes in the worktree, never the agent's
  self-report. Crashed agents with no changes + a no-op gate still fail.
- Failed gates inject the verdict into the retry prompt and record a memory
  fact. Use `--dry-run`/`--json` for programmatic runs.
- Parallel pool (`--agents N`): workers own one attempt each and mail beats +
  results to the dispatcher; gate-passing branches merge in finish order
  (merge train); conflicted branches re-run solo once the pool drains.
- Live view: `GET /api/run/live` exposes runner sessions (with heartbeats);
  the web Orchestrate view shows them in real time during a run.

### MCP Server for Coding Agents

```bash
barkcli mcp          # Start MCP server (JSON-RPC 2.0 over stdio)
barkcli listener     # Start coding agent listener
```

### TUI Management Tabs

| Tab | Key | Description |
|---|---|---|
| 7 Agents | `7` | View registered agents |
| 8 Orchestrate | `8` | View task queue, run cycles |

## Documentation

### For AI Agents

| Doc | Description |
|-----|-------------|
| [AI Agent Prompt](docs/content/AI_AGENT_PROMPT.md) | **Start here** — Copy this into your agent's context to teach it barkcli |
| [Usage Manual](docs/content/USAGE_MANUAL.md) | Complete how-to guide for using barkcli |

### Reference Documentation

- [Commands](docs/content/COMMANDS.md) — Full CLI reference
- [Interfaces](docs/content/INTERFACES.md) — Setup guides
- [Code Context](docs/content/CONTEXT.md) — Link code to tasks
- [Codebase Brain](docs/content/BRAIN.md) — Architecture graph & invariants
- [Advanced](docs/content/ADVANCED.md) — Sessions, checkpoints, sprints
- [MCP Agents](docs/content/MCP_AGENTS.md) — Agent integration guide
- [API Reference](docs/content/API_REFERENCE.md) — REST API documentation
- [Web App Guide](docs/content/WEB_APP_GUIDE.md) — Browser interface guide
- [TUI Guide](docs/content/TUI.md) — Ratatui terminal UI reference

<!-- barkcli:context:start -->
## barkcli context
The living project context is auto-maintained by barkcli. Read `project_context.md` before exploring this repository.
<!-- barkcli:context:end -->
