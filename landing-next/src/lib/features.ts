import { MCP_TOOL_COUNT } from "./mcp";
import claimsJson from "./claims.json";

export type ClaimStatus = "shipped" | "partial" | "planned";
export interface Claim {
  status: ClaimStatus;
  code: string[];
  tests: { file: string; name: string }[];
  gap?: string;
  milestone?: string;
}
const CLAIMS = claimsJson as Record<string, Claim>;
export function claimFor(slug: string): Claim {
  return CLAIMS[slug] ?? { status: "planned", code: [], tests: [], milestone: "M0" };
}

export interface FeatureDetail {
  slug: string;
  title: string;
  category: string;
  description: string;
  code: string;
  gradient: string;
  iconName: string;
  overview: string;
  capabilities: string[];
  cliExamples: {
    cmd: string;
    desc: string;
    /** Shell commands run before `cmd` when recording (prepare a card, a run, …). */
    setup?: string[];
    /** Long-running command (e.g. `serve`): the recorder captures its startup output. */
    live?: boolean;
    /** Why this example has no recorded output (e.g. the reply comes from a paid agent). */
    unrecorded?: string;
  }[];
  architecture: {
    title: string;
    description: string;
  }[];
  docsHref: string;
}

export const FEATURES_DATA: FeatureDetail[] = [
  {
    slug: "collective-memory",
    title: "Collective memory",
    category: "Persistence & Graph",
    description:
      "Every agent run becomes a node in a local contribution graph (.board/runs). Nodes earn evidence from independent verification and reuse, recommendations rank under-explored work, and the strongest verified results go into every agent's context.",
    code: "$ barkcli analyze",
    gradient: "from-amber-500/20 to-orange-500/20",
    iconName: "Brain",
    overview:
      "Collective memory keeps what agents learn instead of losing it with each context window. Every run (and every note you publish with `barkcli contribute`) is a node with parents, author, gate result and verifications. A node is verified only when a different identity re-checks it; the top verified results are added to the context packs agents start from.",
    capabilities: [
      "Contribution graph of every run, stored as JSON in .board/runs (local, rebuildable, git-ignored by default)",
      "Evidence score = ln(1 + independent verifications) + 0.5 × reuse + 0.25 when the gate passed; self-verification is rejected",
      "Neglected-branch nudging: work with no follow-ups is surfaced as under-explored",
      "Next experiments ranked by an upper-confidence-bound score (evidence plus an exploration bonus), shown with the score",
      "Top 3 independently verified, gate-passed contributions are injected into agent context packs",
      "Notes published with `barkcli contribute` start unverified and earn no gate bonus",
      "Runs locally with no vector database",
    ],
    cliExamples: [
      {
        cmd: "barkcli analyze",
        desc: "Show the contribution graph: verified share, leading work, neglected branches and ranked next experiments.",
        setup: [
          "barkcli contribute --title \"Retry wrapper fixes the flaky upload test\" --kind insight --author agent-a",
          "barkcli contribute --title \"Cache the token between requests\" --kind hypothesis --author agent-b",
        ],
      },
      {
        cmd: "barkcli contribute --title \"Batching cuts API calls by half\" --kind hypothesis",
        desc: "Publish an unverified hypothesis; another identity verifies it with `barkcli verify-run`.",
      },
    ],
    architecture: [
      {
        title: "Local node storage",
        description: "Run records in .board/runs/*.json track parents, author, gate result and verifications; the graph is rebuilt from them on every read.",
      },
      {
        title: "Evidence & acceptance scoring",
        description: "Evidence = ln(1 + independent verifications) + 0.5 × reuse + 0.25 if the gate passed. Manual notes have no gate.",
      },
      {
        title: "Context injection",
        description: "Each context pack lists the three highest-evidence verified contributions with their run id and score; agents can also query the graph through the MCP contribution tools.",
      },
    ],
    docsHref: "/docs/concepts/code-context",
  },
  {
    slug: "real-local-agent-chat",
    title: "Real local-agent chat",
    category: "Interactive Agent Harness",
    description:
      "Ask or build with the Claude Code, Codex or OpenCode CLI you already pay for — in the app or with `barkcli chat`. Ask turns are read-only and stream text and tool calls; Build turns run in an isolated worktree behind your tests.",
    code: '$ barkcli chat "Where is the retry logic?"',
    gradient: "from-emerald-500/20 to-teal-500/20",
    iconName: "Terminal",
    overview:
      "Chat with your own coding agents without a proxy or token markup. An Ask turn runs the agent CLI in its read-only plan mode in your project root and streams its reply; the provider session is saved, so the next turn on the same thread resumes it (Claude Code and OpenCode; Codex starts fresh). Build turns go through a worktree and the test gate instead.",
    capabilities: [
      "Runs Claude Code, Codex and OpenCode with your own subscriptions; other CLIs (Cursor included) are detected but cannot run turns — any MCP client can still use barkcli's tools via `barkcli mcp`",
      "No token markup and no intermediary: the agent CLI runs locally",
      "Ask turns are read-only (plan mode) in the project root; Build turns run in an isolated git worktree with a test gate",
      "`barkcli chat \"<message>\"` streams a read-only turn in the terminal (`--provider`, `--thread`)",
      "Provider credentials are checked before every run: Settings → Agents shows Connected / Sign-in needed / Not runnable / Not installed, and threads only offer providers that pass the check",
      "Streams normalized agent text and tool-call events",
      "Provider sessions persist per thread, so follow-up turns resume the same Claude Code or OpenCode session",
    ],
    cliExamples: [
      {
        cmd: 'barkcli chat "Where is the retry logic?" --provider claude-code',
        desc: "Ask a read-only question from the terminal; the reply streams as it arrives.",
        unrecorded: "Not recorded: the reply comes from your own Claude Code subscription, and the recorder never calls paid models.",
      },
      {
        cmd: 'barkcli chat "Hi" --provider cursor',
        desc: "Providers that cannot run turns are refused with the list of ones that can.",
      },
    ],
    architecture: [
      {
        title: "Process supervision",
        description: "barkcli spawns local agent CLIs and parses their JSON event streams. Claude Code runs accept live steering over its stream-json stdin (POST /api/runs/{id}/steer); Codex and OpenCode runs are one-shot and say so.",
      },
      {
        title: "Worktree isolation for Build turns",
        description: "Every Build turn runs in its own git worktree on a bark/<slug> branch, so your working branch stays untouched until you merge.",
      },
    ],
    docsHref: "/docs/interfaces/web",
  },
  {
    slug: "quick-open",
    title: "Quick open & command runner",
    category: "Developer Ergonomics",
    description:
      "⌘P opens any file in the project with a syntax-highlighted preview; ⌘⇧R runs your tests, builds and git commands in the project root and streams the output as it runs.",
    code: "$ barkcli serve --open # then ⌘P or ⌘⇧R",
    gradient: "from-blue-500/20 to-cyan-500/20",
    iconName: "Search",
    overview:
      "Quick open searches the project's file tree by name and previews the selected file with syntax highlighting and line numbers; from there you can open it in your editor or ask Bark about it. The command runner lists the commands Bark detected for the project (test, build, lint) or takes any shell command, runs it in the project root with your shell, and shows stdout and stderr line by line while it runs. File references like `src/auth.rs:12:5` in the output are links that open your editor at that line.",
    capabilities: [
      "⌘P: file search over the project tree with a highlighted preview (language from the file extension)",
      "⌘⇧R: detected project commands or any shell command, run in the project root",
      "Output streams as the command runs, with exit code and duration at the end",
      "`path:line[:col]` in output opens your editor at that line (URLs are left alone)",
      "Copy output and run again; commands time out after 120 s by default",
    ],
    cliExamples: [
      {
        cmd: "barkcli serve --open",
        desc: "Open the app, then press ⌘P for quick open or ⌘⇧R for the command runner.",
        unrecorded: "starts the web app and opens a browser; there is no terminal output to show",
      },
    ],
    architecture: [
      {
        title: "Streaming command runner",
        description: "`POST /api/exec/stream` starts the command with your shell and sends each stdout/stderr line as a server-sent event, then an exit event. Closing the runner stops the command.",
      },
      {
        title: "Highlighted preview",
        description: "The preview renders the file through rehype-highlight with theme colors; long files show the first 800 lines.",
      },
    ],
    docsHref: "/docs/code-context",
  },
  {
    slug: "automations",
    title: "Automations",
    category: "Scheduled Execution",
    description:
      "Schedule agent runs on an interval or a cron expression. Each due intent runs the normal loop — worktree, test gate, merge train — and its last result is recorded.",
    code: '$ barkcli schedule add "Update dependencies" --cron "0 9 * * 1"',
    gradient: "from-rose-500/20 to-red-500/20",
    iconName: "Clock",
    overview:
      "Automations run routine agent work on a schedule: dependency updates, doc sync, small fixes. `barkcli serve` (and the desktop app) runs due schedules every 30 seconds, so nothing else needs to stay running. Each run goes through `barkcli run --yes`: isolated worktree, test gate, merge train.",
    capabilities: [
      "Interval (`--every 30m`, `1h`, `1d`) or cron (`--cron \"0 9 * * 1-5\"`, local time) schedules",
      "The first run happens at the first scheduled time, not on creation",
      "Due schedules run inside `barkcli serve` and the desktop app every 30 seconds — only schedules created on this machine (others need `barkcli schedule trust <id>`); `barkcli schedule run` also works on its own",
      "Each run uses `barkcli run --yes`: worktree → test gate → merge train; failed tasks are not merged",
      "Last-run status shows passed or failed (a run with failed tasks exits non-zero), in `schedule list` and the Automations view",
      "Unknown flags are rejected instead of being added to the agent's instructions",
      "Registry stored in .board/schedules.json",
    ],
    cliExamples: [
      {
        cmd: 'barkcli schedule add "Update dependencies" --cron "0 9 * * 1"',
        desc: "Run an agent every Monday at 09:00.",
      },
      {
        cmd: "barkcli schedule list",
        desc: "List schedules with their next run and last-run status.",
        setup: ['barkcli schedule add "Summarize the README" --every 1d'],
      },
    ],
    architecture: [
      {
        title: "Scheduler",
        description: "Runs inside `barkcli serve` (every 30 s) or `barkcli schedule run`; each due intent invokes `barkcli run --yes`, and the next run is computed from its interval or cron expression.",
      },
      {
        title: "Test gate safety barrier",
        description: "Unattended runs merge only what passes the project's test gate; when no test command is detected, the gate is skipped and the run says so.",
      },
    ],
    docsHref: "/docs/commands/schedule",
  },
  {
    slug: "mind",
    title: "Mind",
    category: "Project Intelligence",
    description:
      "A compiled snapshot of your project: health score, blockers, stale work, repository problems and next actions, in the CLI and the web dashboard.",
    code: "$ barkcli mind sync && barkcli overview",
    gradient: "from-violet-500/20 to-purple-500/20",
    iconName: "Sparkles",
    overview:
      "Mind compiles your board's cards, blockers, stale work (idle more than 7 days), dependency cycles, sprints and recent sessions, plus repository problems — stale agent worktrees, sessions marked running whose process is gone, and agent branches that no longer merge cleanly — into one snapshot with suggested next actions.",
    capabilities: [
      "Health score (0-100) from completion, blockers, stale cards and dependency cycles, shown in `barkcli overview`, the digest and the web dashboard",
      "Detection of blockers and cards idle more than 7 days",
      "Repository checks: stale agent worktrees, orphaned sessions, and bark/* branches that would conflict with HEAD",
      "Next-action suggestions that name real commands (for example `barkcli unlink <a> <b>` to break a dependency cycle)",
      "Lean living context file (project_context.md): rules, active work and specs — no auto-generated repo overview",
      "One idempotent managed block wired into CLAUDE.md, AGENTS.md, Cursor, Copilot, Gemini, Windsurf, Cline, and Zed",
      "Computed offline from local files; no external boards are queried",
    ],
    cliExamples: [
      {
        cmd: "barkcli mind sync && barkcli overview",
        desc: "Rebuild the snapshot and print the health overview with next actions.",
      },
      {
        cmd: "barkcli context digest --polish",
        desc: "Regenerate project_context.md; --polish adds a model-written brief and needs a provider.",
      },
    ],
    architecture: [
      {
        title: "Snapshot compiler",
        description: "Aggregates board cards, blockers, sprints, recent sessions, worktree inventory and branch merge checks into .board/mind/<board>.json.",
      },
      {
        title: "Living context compiler",
        description: "Maintains project_context.md at the repo root with rules, active work and specs, so agents start from current context.",
      },
    ],
    docsHref: "/docs/concepts/projects",
  },
  {
    slug: "skills",
    title: "Skills & Ecosystem Tools",
    category: "Tooling & Extensions",
    description:
      "Install skill playbooks from any git repo with their revision and sha256 pinned in skills.lock. A pinned skill that changes after install is refused, not loaded.",
    code: "$ barkcli skills install owner/repo && barkcli skills lock --verify",
    gradient: "from-indigo-500/20 to-blue-500/20",
    iconName: "Layers",
    overview:
      "Skills are markdown playbooks matched into agent prompts. barkcli ships 15 built-ins and installs more from git repositories (or a bundled skills.sh catalog), recording source, revision and sha256 in skills.lock. Every time skills load, pinned ones are re-hashed; a skill edited after install is refused with a warning.",
    capabilities: [
      "15 built-in engineering skills (TDD, debugging, refactoring, API design, and more)",
      "Install from any git repo (owner/repo or a local path) pinned to commit and sha256, or from a bundled skills.sh catalog",
      "Pinned skills are verified on every load; drift is refused and reported (`barkcli skills lock --verify`)",
      `${MCP_TOOL_COUNT} MCP tools exposed over stdio (\`barkcli mcp\`), counted by \`barkcli tools\``,
      "Detection of external agent tools: fx (runs as an agent backend); deepsec and agent-browser are detected only",
      "Skills reach Claude Code, Codex and OpenCode runs in the task packet; any MCP client, Cursor included, can read them through the skill tools",
    ],
    cliExamples: [
      {
        cmd: "barkcli skills lock --verify",
        desc: "Re-hash every pinned skill against skills.lock.",
        setup: [
          "mkdir -p vendor-skills && printf -- '---\\nname: Review\\ndescription: Review a diff\\ntriggers: [review]\\n---\\nCheck tests first.\\n' > vendor-skills/review.md",
          "cd vendor-skills && git init -q && git add -A && git -c user.email=a@b -c user.name=a commit -qm skill",
          "barkcli skills install ./vendor-skills",
        ],
      },
      {
        cmd: "barkcli tools",
        desc: "External agent tools with install status, plus barkcli's MCP tool count.",
      },
    ],
    architecture: [
      {
        title: "Pinned lockfile",
        description: "skills.lock at the repo root records source, revision and sha256 of each installed skill; the loader refuses a pinned skill whose file no longer matches.",
      },
      {
        title: "MCP discovery",
        description: "MCP clients list barkcli's tools with JSON schemas over stdio (`barkcli mcp`).",
      },
    ],
    docsHref: "/docs/commands/skills",
  },
  {
    slug: "board-traceability",
    title: "Board + Traceability",
    category: "Git-Native Specs",
    description:
      "Cards live in YAML .board files committed with your code. Link a card to a spec, link requirements to code and tests, and see the chain with `barkcli spec trace`.",
    code: '$ barkcli add "Implement login" --spec auth',
    gradient: "from-zinc-500/20 to-neutral-500/20",
    iconName: "FolderOpen",
    overview:
      "Boards are plain YAML files (`tasks.board`) in your repository, so task changes show up in `git diff`, travel with branches, and merge with your code. `barkcli init` installs a git merge driver for `.board` files: two branches that each add cards merge without a conflict, and a card edited differently on both sides is still reported as a conflict. Specs and their requirements are kept locally in `.board/`; `spec trace` shows each requirement with its linked code, tests, tasks and the cards that carry the spec.",
    capabilities: [
      "Cards in YAML `.board` files tracked by git: diff, branch, merge and revert them like code",
      "`barkcli init` installs a card-aware merge driver (`*.board merge=barkcli` in .gitattributes): concurrent card adds merge cleanly; the same card changed on both sides is a conflict",
      "`barkcli add \"…\" --spec <id>` sets the card's spec_id",
      "`spec link-code`, `spec link-test` and `spec link-task` attach files, tests and tasks to a requirement",
      "`spec trace <id>` lists the spec's cards and, per requirement, its code, tests, tasks and stale flags",
      "Specs and requirements are stored locally in `.board/` (git-ignored), not in a cloud service",
    ],
    cliExamples: [
      {
        cmd: 'barkcli add "Implement login" --spec auth',
        desc: "Add a card linked to the `auth` spec.",
      },
      {
        cmd: "barkcli spec trace auth",
        desc: "Follow a spec to its cards, code and tests.",
        setup: [
          'barkcli spec create "Auth"',
          'barkcli spec add-req auth "Users can log in"',
          "barkcli spec link-code auth req-users-can-log-in src/login.js",
          "barkcli spec link-test auth req-users-can-log-in test/login.test.js",
          'barkcli add "Implement login" --spec auth',
        ],
      },
      {
        cmd: "barkcli list",
        desc: "After merging two branches that each added a card: both cards, no conflict.",
        setup: [
          "git add -A && git commit -qm cards",
          'git checkout -qb feature && barkcli add "Card from feature" && git commit -qam feature',
          'git checkout -q main && barkcli add "Card from main" && git commit -qam main',
          "git merge --no-edit -q feature",
        ],
      },
    ],
    architecture: [
      {
        title: "Board merge driver",
        description: "`barkcli merge-driver` does a three-way merge of `.board` YAML by card id: a card added, moved or deleted on one side is taken from that side; a card changed on both sides fails the merge so git marks the file conflicted. It needs `barkcli` on PATH when git runs it.",
      },
      {
        title: "Spec traceability",
        description: "Cards carry an optional spec_id; requirements carry linked code paths, tests and task ids. `spec trace` and `spec coverage` read both.",
      },
    ],
    docsHref: "/docs/concepts/boards",
  },
  {
    slug: "agent-queue",
    title: "Agent Queue",
    category: "Task Dispatch & Fleet",
    description:
      "Tasks go to OpenCode, Claude Code, Codex, a script or a human. Claim with a lease, work in a worktree, and complete only when the project's tests pass.",
    code: 'barkcli run "Add Stripe checkout" --agents 3 --yes',
    gradient: "from-green-500/20 to-emerald-500/20",
    iconName: "Bot",
    overview:
      "barkcli coordinates several coding agents at once: tasks are claimed under heartbeat leases, each attempt runs in its own worktree, the test gate decides what passes, and passing branches land through a merge train. Completing a task through MCP or the server also runs the gate first, and every failed attempt says why it failed.",
    capabilities: [
      "Task claiming with heartbeat leases; an expired lease releases the task",
      "Completion is gated: MCP `task_complete` and the server's complete route refuse when the test gate fails (no tests detected is reported as unverified)",
      "Failed attempts are classified: gate_failed, timed_out, merge_conflict, agent_error or no_changes",
      "Retry prompts include the previous attempt's gate diagnostics",
      "Code-index evidence from LeanToken when the leantoken binary is installed",
      "Builder and Reviewer role profiles; an independent verifier review is opt-in",
      "Parallel worktrees: up to N agents at once on separate branches",
      "Merge train: branches that pass the gate merge in finish order; a conflicted branch is re-queued for a solo attempt",
      "Human review queue across projects; without --yes, passing branches wait for your merge",
    ],
    cliExamples: [
      {
        cmd: 'barkcli run "Add a health check endpoint" --agents 2 --yes',
        desc: "Plan the intent, run tasks in parallel worktrees behind the test gate, and merge what passes.",
      },
      {
        cmd: "barkcli review queue",
        desc: "Open the human review queue.",
        setup: ["barkcli move add-rate-limiting-to-the-api-client review"],
      },
    ],
    architecture: [
      {
        title: "Merge train",
        description: "The gate runs each branch's tests in its worktree; passing branches merge into main in finish order, and conflicted branches re-run solo.",
      },
      {
        title: "Gated completion",
        description: "A task is only marked done after the gate passes, whether it finishes inside `barkcli run` or through MCP / the HTTP API.",
      },
    ],
    docsHref: "/docs/concepts/tasks",
  },
  {
    slug: "memory",
    title: "Memory",
    category: "4-Tier Architecture",
    description:
      "Four-tier local project memory with hybrid BM25 + TF-IDF search, plus a capped, provenance-tracked core memory for the native agent. Local by default.",
    code: '$ barkcli memory search "auth errors"',
    gradient: "from-teal-500/20 to-cyan-500/20",
    iconName: "Database",
    overview:
      "Project memory keeps lessons, conventions and decisions across agent sessions in .board/memory, searched with BM25 keyword matching plus TF-IDF similarity. The native agent (`barkcli agent run`) adds a small core memory that records where each entry came from and drops entries whose files are gone. Nothing leaves your machine unless you opt in to model-assisted refinement.",
    capabilities: [
      "Four memory tiers: Working, Short-term, Long-term, External; entries promote by access count and age (`barkcli memory consolidate`)",
      "Hybrid ranking: 0.6 × BM25 + 0.4 × TF-IDF cosine, boosted by tier and recency; search prints each hit's score",
      "Native agent memory: capped core memory (6,000 characters) with provenance and file anchors, delta-only writes, injection filtering, and full-text search over this project's past sessions",
      "Decisions recorded as project facts (`barkcli memory fact add \"…\" --category decision`) and as tagged long-term memories",
      "Local by default: memory ingest sends nothing to a model provider unless you set runtime.memory_llm_refine (or BARKCLI_MEMORY_LLM_REFINE=1)",
    ],
    cliExamples: [
      {
        cmd: 'barkcli memory search "auth"',
        desc: "Search project memory; each hit shows its tier and hybrid score.",
        setup: [
          'barkcli memory add "OAuth refresh must happen before the token expires" --tier long-term',
          'barkcli memory add "Auth errors from the proxy are retried twice" --tier short-term',
        ],
      },
      {
        cmd: 'barkcli memory add "Use sha256 for skill checksums" --tier long-term',
        desc: "Store a rule in long-term project memory.",
      },
    ],
    architecture: [
      {
        title: "Hierarchical tiering",
        description: "Entries promote between tiers based on access count and age (`memory consolidate`); searches bump access counts, so useful memories rise.",
      },
      {
        title: "Hybrid search pipeline",
        description: "Okapi BM25 keyword relevance combined with TF-IDF cosine similarity, computed locally with no vector database.",
      },
    ],
    docsHref: "/docs/commands/memory",
  },
  {
    slug: "codebase-brain",
    title: "Codebase Brain (3D)",
    category: "Architecture & Invariants",
    description:
      "A knowledge graph of your repository: packages discovered from Cargo workspaces, npm/pnpm workspaces and Python packages, with the commit they were found at. Browse it in 2D and 3D.",
    code: "$ barkcli brain stats && barkcli serve --open",
    gradient: "from-cyan-500/20 to-blue-500/20",
    iconName: "Brain",
    overview:
      "The Codebase Brain maps what is in your repository from its manifests — Cargo workspace members, npm and pnpm workspaces, Python packages and top-level packages — with evidence file paths and the commit they were discovered at. In the barkcli repository itself it also carries curated services and architectural invariants; other repositories get discovered facts only.",
    capabilities: [
      "Package discovery from Cargo workspaces, npm/pnpm workspaces, Python packages and top-level manifests",
      "Each discovered node records its manifest file and the commit SHA it was found at",
      "No invented architecture: curated services and invariants appear only in the barkcli repository",
      "Persistent architecture knowledge kept separate from transient session activity",
      "Interactive 2D and 3D graph with entity-kind icons",
      "Progressive 2D flow: a small anchor map that expands one neighbourhood at a time, with a full map on request",
      "Graph invariants and conventions are added to the context packs agents start from",
    ],
    cliExamples: [
      {
        cmd: "barkcli brain stats",
        desc: "Node and edge counts by kind and layer, plus the most connected nodes.",
        setup: [
          "mkdir -p packages/ui packages/api && echo '{}' > packages/ui/package.json && echo '{}' > packages/api/package.json",
          "printf '{\\n  \"name\": \"demo\",\\n  \"workspaces\": [\"packages/*\"]\\n}\\n' > package.json && git add -A && git commit -qm workspaces",
        ],
      },
      {
        cmd: "barkcli brain graph",
        desc: "List every node and edge (use --json for machine output).",
        setup: [
          "mkdir -p packages/ui packages/api && echo '{}' > packages/ui/package.json && echo '{}' > packages/api/package.json",
          "printf '{\\n  \"name\": \"demo\",\\n  \"workspaces\": [\"packages/*\"]\\n}\\n' > package.json && git add -A && git commit -qm workspaces",
        ],
      },
    ],
    architecture: [
      {
        title: "Manifest-based analyzer",
        description: "Reads Cargo.toml workspace members, package.json workspaces, pnpm-workspace.yaml, Python package directories and top-level manifests; no fallback guesses.",
      },
      {
        title: "Invariants in context",
        description: "Invariant and convention nodes from the graph are added to agent context packs (in the barkcli repository these are curated design rules).",
      },
      {
        title: "Source evidence",
        description: "Nodes carry evidence file paths and the commit SHA; the 3D inspector shows them.",
      },
    ],
    docsHref: "/docs/code-context",
  },
  {
    slug: "continuous-releases",
    title: "Continuous Releases",
    category: "Distribution & CI/CD",
    description:
      "Every merge to master cuts a release: the version is bumped and tagged, binaries and the Mac app are built and published, and the installer is tested against the published release.",
    code: "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh",
    gradient: "from-amber-500/20 to-emerald-500/20",
    iconName: "Rocket",
    overview:
      "When a commit lands on master, a GitHub Actions job bumps the patch version in every workspace crate and the desktop config, tags the release with the commit log since the last tag, and starts the release workflow. That workflow builds the CLI for macOS and Linux, packages the Apple-silicon Mac app, publishes the assets with a SHA256SUMS file, then installs the published release on Linux and macOS to check that the installer delivers that version.",
    capabilities: [
      "Patch version bumped across all workspace crates and desktop/tauri.conf.json on each master merge",
      "CLI binaries for macOS (Apple silicon, Intel) and Linux (x86_64, aarch64)",
      "Bark.app for Apple silicon as Bark.dmg and Bark-macOS.tar.gz, ad-hoc signed (not notarized)",
      "Release notes generated from the merged changes; the tag carries the commit log",
      "SHA256SUMS covering every CLI archive and the Mac app",
      "After publishing, CI installs the release with install.sh on Linux and macOS and checks the version",
      "One release run per version: a repeat dispatch of the same tag waits for the running one",
      "`barkcli update` replaces the binary only with a newer release, never an older one",
    ],
    cliExamples: [
      {
        cmd: "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh",
        desc: "Install the latest published release.",
      },
      {
        cmd: "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | BARKCLI_VERSION=v0.4.66 sh",
        desc: "Pin a specific version.",
      },
    ],
    architecture: [
      {
        title: "Auto-release on merge",
        description: "`auto-release-on-merge.yml` runs `scripts/auto_release_on_master.sh` (serialized by a concurrency group): bump, commit, tag, then `gh workflow run release.yml` — a tag pushed by the workflow token alone would start nothing.",
      },
      {
        title: "Release workflow",
        description: "Builds the CLI matrix and the Mac app, writes checksums, publishes the GitHub release, then runs the install smoke test. The Linux desktop bundle is built when possible but never blocks a release.",
      },
    ],
    docsHref: "/docs/getting-started",
  },
  {
    slug: "interactive-threads",
    title: "Interactive Threads & Timeline",
    category: "Agent Collaboration & Surfaces",
    description:
      "Each card is a thread: your prompts, the agent's replies and every run, stored locally. A dashed timeline on the left marks each turn; hover one to see its status, duration, diff stats and files changed.",
    code: "$ barkcli serve --open",
    gradient: "from-indigo-500/20 to-purple-500/20",
    iconName: "Bot",
    overview:
      "Threads keep the conversation and the work together. Thread events are appended to files in `.board/threads/` and runs to `.board/runs/`, on your machine. In the web and desktop app, a dashed rail beside the transcript has one tick per turn: hover or arrow through it to preview a turn, click to jump to it. The surfaces panel opens the plan, changes, checks, evidence, files, terminal, browser and device preview as closable tabs, each with a single-letter key.",
    capabilities: [
      "Dashed turn timeline: one tick per prompt; hover shows the prompt, reply, run status, duration, +/− lines and the number of files changed",
      "A turn shows only its own run (matched by run id) — never details borrowed from another run",
      "Keyboard: ↑/↓, Home/End and Enter on the timeline",
      "Surface launcher with letter keys — B Browser, T Terminal, F Files, D Diff, P Plan, E Evidence, K Checks, M Device — also inside the + menu",
      "Surfaces open as tabs with close buttons",
      "Thread events and runs are stored locally under `.board/`",
    ],
    cliExamples: [
      {
        cmd: "barkcli serve --open",
        desc: "Open the app; each card's thread shows the timeline and surfaces.",
        unrecorded: "starts the web app and opens a browser; there is no terminal output to show",
      },
      {
        cmd: 'barkcli run "Add a health check endpoint" --agents 2 --yes',
        desc: "A run appends its events to the card's thread, which the timeline then shows.",
      },
    ],
    architecture: [
      {
        title: "Turn timeline",
        description: "Groups thread events into turns at each user message and matches each turn to its run by run id (falling back to position only when events carry no run id).",
      },
      {
        title: "Surfaces panel",
        description: "One list of surfaces drives the buttons, the + menu and the letter keys, so a key always opens what its label says.",
      },
    ],
    docsHref: "/docs/interfaces",
  },
  {
    slug: "inbuilt-browser",
    title: "Inbuilt Web Browser",
    category: "Live Surfaces & Previews",
    description:
      "A browser surface inside Bark for your local dev servers and any web page, next to the agent's diff and terminal. It lists the dev servers running on common ports so you can open one with a click.",
    code: "$ barkcli serve --open # then press B",
    gradient: "from-blue-500/20 to-emerald-500/20",
    iconName: "Globe",
    overview:
      "Open the Browser surface (B) to preview what an agent built without leaving the thread. Local dev servers load directly, so hot reload and WebSockets keep working. External pages load through Bark's local proxy in a sandbox with an opaque origin, so a page you open cannot call Bark's API. The start page checks common dev-server ports and lists the ones that are running.",
    capabilities: [
      "Address bar with back, forward and reload that follow the pages you visited",
      "Start page lists dev servers accepting connections on common ports (3000, 4321, 5173, 8080 and others), plus one-click presets",
      "Local servers (localhost, 127.0.0.1, *.local) load directly; external URLs go through the local /api/proxy",
      "Proxied pages are sandboxed without same-origin access and served with a CSP sandbox header, so they cannot reach Bark's API or storage",
      "Opens as a tab next to Terminal, Files, Diff, Plan, Evidence and Checks",
    ],
    cliExamples: [
      {
        cmd: "barkcli serve --open",
        desc: "Open Bark, then press B for the Browser surface.",
        unrecorded: "starts the web app and opens a browser; there is no terminal output to show",
      },
    ],
    architecture: [
      {
        title: "Direct local, proxied external",
        description: "Local dev servers load in the iframe on their own origin. External pages go through `/api/proxy`, which removes frame-blocking headers and adds `Content-Security-Policy: sandbox`; the iframe never gets `allow-same-origin` for them.",
      },
      {
        title: "Dev-server detection",
        description: "`GET /api/dev-servers` tries a TCP connection to each common port on 127.0.0.1 (250 ms timeout, skipping Bark's own port) when the start page opens.",
      },
    ],
    docsHref: "/docs/web-app-guide",
  },
  {
    slug: "modern-analytics",
    title: "Modern Delivery Analytics",
    category: "Metrics & Throughput",
    description:
      "See what got delivered: cards and effort per column, a priority breakdown, and a terminal report with completion rate and delivered effort for any time window.",
    code: "$ barkcli report 7d",
    gradient: "from-emerald-500/20 to-indigo-500/20",
    iconName: "BarChart3",
    overview:
      "The Reports view in the web and desktop app charts cards and effort points per column (switch between All, Cards and Effort) and a donut of cards by priority that includes every priority on the board. `barkcli report [since]` prints the same numbers in the terminal for a window like `7d`, `2w` or a date: the cards completed in that window, the effort they delivered, and the board's completion rate. Everything is computed from your board files.",
    capabilities: [
      "Column chart of cards and effort points, with All / Cards / Effort views",
      "Priority donut and legend built from every priority on the board (critical, high, custom ones), in theme colors",
      "`barkcli report [since]` — window as `7d`, `2w`, `7 days ago` or a date; lists only cards completed in it",
      "Completion rate and delivered effort in the report, and in `--json` for scripts",
      "`barkcli report --sprint <name>` shows a sprint's effort burndown",
    ],
    cliExamples: [
      {
        cmd: "barkcli report 7d",
        desc: "What got done this week, with completion rate and delivered effort.",
        setup: ['barkcli add "Ship the health endpoint" -c done --effort 3'],
      },
    ],
    architecture: [
      {
        title: "Board-file aggregation",
        description: "Counts and effort come straight from the `.board` YAML; a card counts as completed in a window when it is in done and was last updated inside it.",
      },
      {
        title: "Theme-aware charts",
        description: "Recharts with colors from the app's theme variables, so charts and tooltips follow light and dark themes.",
      },
    ],
    docsHref: "/docs/web-app-guide",
  },
  {
    slug: "worktree-cleanup",
    title: "Worktree Cleanup",
    category: "Workspace Hygiene",
    description:
      "Every agent checkout with its size on disk, merge state, and age in Settings → Worktrees. Merged and stale checkouts are removed only after a confirmation that names each worktree and the space it frees.",
    code: "$ barkcli serve --open # Settings → Worktrees",
    gradient: "from-sky-500/20 to-emerald-500/20",
    iconName: "GitBranch",
    overview:
      "Isolated worktrees are what keep agents from contaminating your checkout, but abandoned attempts add up. Bark inventories each managed checkout, measures what it actually occupies (skipping shared build caches), and lets you reclaim space without guessing.",
    capabilities: [
      "Size on disk per checkout, with symlinked build caches excluded so numbers are honest",
      "Merge detection against the base branch plus age and live-run status",
      "A confirmation step that names each worktree and the space it frees before anything is deleted",
      "Hard protection for active runs, uncommitted changes, and unmerged commits",
      "Folders git no longer lists are removable only when they hold nothing but build output (node_modules, target, dist…); any other file keeps the folder",
      "Unmerged stale branches are kept after their checkout is removed, so commits survive",
    ],
    cliExamples: [
      {
        cmd: "GET /api/worktrees/inventory",
        desc: "Inspect every agent checkout and what it costs.",
      },
      {
        cmd: 'POST /api/worktrees/cleanup {"slugs":["run-123"],"dry_run":true}',
        desc: "Preview exactly what a cleanup would free before it runs.",
      },
    ],
    architecture: [
      {
        title: "Ground Truth from Git",
        description: "The inventory walks `git worktree list` and the worktree directory, so deleted checkouts and orphaned folders are both reported instead of silently assumed.",
      },
      {
        title: "Conservative Removal Rules",
        description: "A checkout is removable only when its branch is merged and the tree is clean, or when it is stale with no live run; the server re-checks every slug before deleting.",
      },
      {
        title: "Branch-Safe Cleanup",
        description: "Merged `bark/*` branches are deleted with their checkout; stale unmerged branches are left in place so their commits stay recoverable.",
      },
    ],
    docsHref: "/docs/web-app-guide",
  },
];

export function getFeatureBySlug(slug: string): FeatureDetail | undefined {
  return FEATURES_DATA.find((f) => f.slug === slug);
}
