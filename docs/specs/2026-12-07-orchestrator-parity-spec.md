# Spec: Orchestrator-inspired barkcli — observable fleet, feedback loop, and website

**Date:** 2026-12-07 · **Status:** proposed, source-backed · **Owner:** maintainers

## 1. Why

Orchestrator.inc (Apache-2.0, `OrchestratorInc/agent-orchestrator`) has made one idea
legible: running a fleet of coding agents is a *supervision* problem, not a chat
problem. Its board lanes are derived from live PR/CI/review facts, failed checks are
routed back to the worker that owns the branch, and a phone can answer an agent.
barkcli already owns the harder part — intent → plan → isolated worktree → test gate
→ SHA-256 receipts → merge train — but its surface exposes less of that state and
does not route external feedback back automatically.

Goal: close the observability/feedback gap without weakening barkcli's local-first,
deterministic verification core, and rebuild the marketing site around the same story.

## 2. Sources (read 2026-12-07)

- Product: <https://orchestrator.inc/> — hero, Board, Feedback loop, Agents, Mobile,
  Cloud, Pricing, FAQ; 15.5k GitHub stars shown at fetch time.
- Code: <https://github.com/OrchestratorInc/agent-orchestrator> — README,
  `docs/architecture.md`.
- Architecture facts used: Go daemon + Electron/React frontend; SQLite durable facts
  with display status **computed at read time**; CDC via DB triggers → `change_log` →
  poller → broadcaster → SSE; SCM observer polls PRs every 30s; runtime reaper polls
  every 5s; per-session worktrees; TUI↔Chat controller handoff with generation fences;
  QR-paired mobile app; hosted cloud sandboxes; ~38 agent harnesses.

## 3. Current barkcli state (verified against the repository)

Workspace has 12 members. New `barkcli-kernel` (append-only log, bus, cancellation,
tool pipeline, layered config) and `barkcli-runtime` (native agent: DeepSeek/Anthropic/
OpenAI/OpenRouter/Ollama providers, Seatbelt/bubblewrap sandbox, turn/step loop, ACP)
exist but the kernel is **not yet wired into server/CLI run paths** (strangler
migration). `barkcli-server` is modularised into `routes/<domain>.rs` with a route
table snapshot test. The older file-is-truth core remains primary: `*.board` YAML,
thread JSONL, run records, receipts; the core `event_sourced/` layer is additive.

### Capability comparison

| Capability | Orchestrator | barkcli today | Decision |
|---|---|---|---|
| Isolation per task | Git worktree | Git worktree + claim leases (stronger) | Keep |
| Verification | PR checks + reviewer | SHA-256 receipts, test gate, anti-cheat lints (stronger) | Keep/ deepen |
| Board lanes | Derived from PR/CI/review facts | Derived from column + liveness + proposals | Adopt fact derivation |
| Feedback loop | PR failures/comments routed to owning agent | Manual `request-changes` from review digest | Adopt automatic routing |
| Live updates | SQLite CDC → SSE | `notify` + broadcast WS; kernel streams unused in server | Adopt CDC-equivalent |
| Agent breadth | ~38 harnesses, per-project worker/reviewer | 6 native providers + 4 runnable CLI adapters, `BARKCLI_AGENT_CMD` | Expand honestly |
| TUI↔Chat handoff | Controller generation + native conversation | Unrelated project handoff; summary seed only | Spec as separate bet |
| Mobile | QR-paired native apps, push | Responsive web, remote serve | Spec as web-first bet |
| Cloud | Hosted sandboxes | Explicitly local-only; iOS frozen | Spec as opt-in bet |

## 4. Invariants

1. Local-first remains the default; cloud/mobile are opt-in and never required.
2. Never replace the deterministic gate with agent self-report; receipts stay authoritative.
3. Display status is derived, never stored — new lane logic follows this rule.
4. Every new subsystem has a flag and an expiry condition (`docs-truth-sync`).
5. Public claims must be checkable against code; "Planned" is labelled as such.
6. Components stay under ~400 lines; UI remains calm, neutral, one accent (`ui-simplify`).

## 5. Phases (all specified; implementation order below)

### Phase A — Fact-derived board and feedback loop (first implementation)
- **A1 Kernel → server live stream.** Wire `barkcli_kernel::log`/`bus` into server SSE
  behind `BARK_KERNEL_STREAM=1`; keep existing WS as default. Expiry: remove flag when
  parity is proven with no regressions.
- **A2 PR/CI fact store.** Persist `pull_request`, `pr_check`, `pr_review` facts from a
  read-only SCM observer (GitHub/GitLab adapters behind capability ports). Never store
  display status.
- **A3 Derived lanes.** Extend `classify_status_group_with` with PR-derived lanes:
  `needs_you`, `working`, `in_review`, `ci_failed`, `ready_to_merge`, `merged`, using a
  documented precedence. Existing thread groups must not regress.
- **A4 Feedback routing.** Generalise `request-changes` into an automatic feedback
  dispatcher: failed check/review comment/conflict → owning session → queued prompt with
  concise evidence. Human approval gate remains explicit.
- **Exit:** unit tests for lane precedence and feedback idempotency; route snapshot
  update; no stored display status; `cargo test --workspace` green.

### Phase B — Agent experience
- **B1 Roles:** planner / scoped worker / independent evaluator per project; no 7-role
  chains (blueprint guardrail).
- **B2 Provider matrix:** generate a capability matrix from `ProviderCapabilities`, show
  runnable vs probe-only honestly; add adapters opportunistically (Gemini CLI, Cursor,
  Copilot, Aider, Goose) via ACP/BYOS rather than bespoke wrappers.
- **B3 Session deck:** per-session tabs for chat, terminal, files, review, browser preview
  using existing `SurfacesPanel`, `ThreadTerminalDrawer`, `inbuiltBrowser`; panels opt-in.
- **B4 TUI↔Chat handoff:** durable controller generation, native conversation ID,
  CAS transition, outbox for messages during the gap; start with Claude/Codex ACP only.
- **Exit:** handoff preserves transcript and branch ownership; probe-only providers are
  visibly labelled; web tests green.

### Phase C — Mobile pairing (web-first)
- **C1** QR pairing between desktop daemon and a phone browser; short-lived signed token,
  same-network first.
- **C2** Push/notification bridge (Web Push first; native app later — `barkcli-ios/` is
  frozen, do not touch).
- **C3** Phone actions: answer question, approve plan, start task, follow PR/CI, open
  terminal (read-only view acceptable in v1).
- **Exit:** pairing expires; no credentials in logs; security review skill checklist.

### Phase D — Cloud sandboxes (opt-in bet)
- **D1** Remote workspace port implementing the same workspace/port contracts as local
  sandbox; `barkcli serve --cloud` opt-in with explicit consent.
- **D2** Hosted runner manifests; no code or prompts leave the machine without consent.
- **D3** Pricing/account layer only if D1/D2 pass security and cost review.
- **Exit:** default local path unchanged; receipts still verify against remote head SHA.

### Phase E — Website rebuild (this branch)
- Hero: "Stop babysitting agents. Start merging verified work." + live board mockup with
  fact-derived lanes and honest demo label.
- Sections: Features → Board → Feedback loop → Agents → Mobile (labeled Planned where
  true) → Cloud (Planned) → Pricing → FAQ. Keep install CTA, docs/compare nav, JSON-LD,
  llms.txt/ai.txt/pricing.md links.
- Use 21st references: dark Kanban board
  (<https://21st.dev/@TomIsLoading/components/kanban>) for lane layout and dev-tool hero
  (<https://21st.dev/@mokshithgujjeti/components/dev-tool-landing-page>) for the
  hero code/preview split; adapt to graphite tokens, do not paste their visual style.
- **Exit:** `PAGES_BUILD=1 npm --prefix landing-next run build` clean; generated facts
  correct; no false claims; web tests unaffected.

## 6. Risks

| Risk | Mitigation |
|---|---|
| Kernel not wired into server | Feature flag, keep current WS fallback, route snapshot tests |
| New lanes regress thread navigator | Test `classify_status_group_with` exhaustively before switching default |
| SCM tokens/privacy | Read-only scopes, redact in receipts, security-review skill |
| Mobile/cloud contradict local-first positioning | Label Planned on site; opt-in flags; no default change |
| Website redesign breaks SEO | Keep metadata/JSON-LD/sitemap/llms assets; verify static export |
