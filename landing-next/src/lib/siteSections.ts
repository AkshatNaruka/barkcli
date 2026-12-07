// Public marketing copy. Every "Today" claim maps to code; "Planned" items are
// roadmap only. Keep this file in sync via docs-truth-sync, never hand-type counts.
import { MCP_TOOL_COUNT } from "./mcp";

export const HERO = {
  eyebrow: "LOCAL-FIRST · MIT · OPEN SOURCE",
  title: "Stop babysitting agents. Start merging verified work.",
  subtitle:
    "barkcli plans the work, gives every agent an isolated worktree, runs your tests as the gate, and sends you only passing work to review.",
  install: "curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh",
  stats: [
    { value: `${MCP_TOOL_COUNT}`, label: "MCP tools for agents" },
    { value: "5", label: "interfaces, one core" },
    { value: "0", label: "accounts or cloud required" },
  ],
};

export const FEATURE_BLOCKS = [
  {
    kicker: "Orchestrator",
    title: "Describe the outcome. barkcli runs the fleet.",
    body: "Write intent once. barkcli turns it into a plan with acceptance criteria, dispatches scoped workers into separate git worktrees, and comes back when a decision needs you.",
    bullets: [
      "Intent → plan → dispatch → test gate → merge train",
      "Parallel workers with claim leases to prevent overlapping edits",
      "Repo-native boards, specs, memory, and receipts beside your code",
    ],
    state: "Today",
  },
  {
    kicker: "Board",
    title: "The whole fleet, at a glance.",
    body: "Threads are grouped by what they need from you: needs you, working, review, or settled. Every row carries its own project and board, so cross-project work stays actionable.",
    bullets: [
      "Status derived from live activity, not a hand-updated column",
      "One card per thread: task, agent, branch, and review state",
      "Needs-you work is always first",
    ],
    state: "Today",
  },
  {
    kicker: "Feedback loop",
    title: "When checks fail, the owning agent gets the evidence.",
    body: "Today you can send review feedback straight back into a run with `barkcli run --resume` and the review queue. Automatic PR/CI comment routing is being designed against the same durable-fact model.",
    bullets: [
      "Today: review digests become a resumed run with full context",
      "Today: gate failure output is classified and fed back to the worker",
      "Planned: SCM observer routes PR checks and comments automatically",
    ],
    state: "Partial",
  },
  {
    kicker: "Agents",
    title: "Use the agent you already trust.",
    body: "Claude Code, Codex, OpenCode, and any CLI through `BARKCLI_AGENT_CMD`. Native providers cover DeepSeek, Anthropic, OpenAI, OpenRouter, and Ollama. ACP support means barkcli can both drive and be driven.",
    bullets: [
      "BYOS — no token resale, your existing subscriptions",
      "Provider capability matrix marks runnable vs detected-only",
      "Worker, planner, and independent evaluator roles",
    ],
    state: "Today",
  },
  {
    kicker: "Mobile",
    title: "Answer an agent from anywhere.",
    body: "The web app is responsive and a local server can be reached across your network. A QR-paired phone app with push alerts and approve-from-phone actions is on the roadmap.",
    bullets: [
      "Today: responsive web UI and remote `serve --host`",
      "Planned: QR device pairing and short-lived signed tokens",
      "Planned: push notifications for needs-you events",
    ],
    state: "Planned",
  },
  {
    kicker: "Cloud",
    title: "Optional hosted sandboxes — never required.",
    body: "barkcli is local-first by design. Hosted remote workspaces are an opt-in bet: explicit consent, no code or prompts leaving your machine without it, and receipts that still verify against the remote head SHA.",
    bullets: [
      "Today: macOS Seatbelt and Linux bubblewrap sandboxing",
      "Planned: remote workspace port with the same contracts",
      "Planned: opt-in cloud runner, separate from the local default",
    ],
    state: "Planned",
  },
] as const;

export const PRICING = [
  {
    name: "Local",
    price: "$0",
    cadence: "forever",
    note: "Open source under MIT. No account.",
    features: [
      "Unlimited local agents and boards",
      "CLI, TUI, web app, macOS app, VS Code",
      `${MCP_TOOL_COUNT} MCP tools + ACP`,
      "Test gate, receipts, and merge train",
    ],
    cta: "Install now",
    href: "#install",
    featured: true,
  },
  {
    name: "Hosted team",
    price: "$99",
    cadence: "per team / month — planned",
    note: "In development. Not yet available.",
    features: [
      "Multiplayer live agent sessions",
      "Cloud board sync and reliability analytics",
      "Opt-in hosted sandboxes",
      "Same local binary, no forced migration",
    ],
    cta: "Read pricing.md",
    href: "/pricing.md",
    featured: false,
  },
] as const;

export const FAQ = [
  {
    question: "What is barkcli?",
    answer:
      "barkcli is the management layer between humans and AI coding agents. You write intent; barkcli plans it, runs workers in isolated worktrees, gates completion on your real tests, and sends only passing work to review.",
  },
  {
    question: "Is barkcli a project board or a coding agent?",
    answer:
      "It is neither alone. The board is one view of the management layer: intent in, plans out, isolated worktrees, tests as the gate, and a merge train for whatever passes. Agents remain pluggable — barkcli supervises them.",
  },
  {
    question: "Can I use my existing Claude Code, Codex, or OpenCode subscription?",
    answer:
      "Yes. barkcli is BYOS: it drives the agent CLIs already installed and signed in on your machine. It does not resell tokens or require a barkcli account for local work.",
  },
  {
    question: "How does barkcli verify agent work?",
    answer:
      "A task is done only when the project's own tests pass in the worktree. Gate evidence and SHA-256 receipts are recorded in `.board/`, and merges require a verified receipt rather than an agent's self-report.",
  },
  {
    question: "Can agents work in parallel without conflicts?",
    answer:
      "Every worker owns a git worktree and branch, plus a deterministic claim lease over its declared write scope. Passing branches merge through a conflict-aware merge train with integrated-HEAD re-gating.",
  },
  {
    question: "Does barkcli support mobile or cloud?",
    answer:
      "The responsive web app works across your network today. QR-paired mobile control and opt-in hosted sandboxes are planned and labelled as such — local-first remains the default and the macOS native route is the official desktop app.",
  },
  {
    question: "How is this different from Clara or Orchestrator?",
    answer:
      "All three keep work beside the code. barkcli's emphasis is verifiable evidence: chained receipts, anti-cheat lints, pre-execution sandboxing, and an evaluation harness. See the sourced comparison pages for a fact-by-fact breakdown.",
  },
  {
    question: "Is barkcli free?",
    answer:
      "Yes. The local product is MIT-licensed and free forever. A hosted team layer is planned at $99 per team per month and is not required for any local feature.",
  },
] as const;
