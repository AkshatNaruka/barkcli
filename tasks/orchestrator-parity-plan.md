# Plan: Orchestrator-inspired barkcli (spec + website)

Spec: `docs/specs/2026-12-07-orchestrator-parity-spec.md`. Branch: `feat/orchestrator-inspired`.

## Task list (ordered by dependency)

### Phase A — fact-derived board + feedback loop
- [ ] A1: Wire `barkcli-kernel` log/bus into server SSE behind `BARK_KERNEL_STREAM=1`
- [ ] A2: PR/CI fact store + read-only SCM observer port (GitHub/GitLab)
- [ ] A3: Derived lanes in `classify_status_group_with` (needs you / working / in review / ci failed / ready to merge)
- [ ] A4: Automatic feedback routing to owning session; keep human approval gate
- [ ] Checkpoint A: lane precedence tests, feedback idempotency, route snapshot updated

### Phase B — agent experience
- [ ] B1: Planner / worker / evaluator role profiles per project
- [ ] B2: Generated provider capability matrix with honest runnable/probe-only labels
- [ ] B3: Per-session surface deck (chat, terminal, files, review, browser)
- [ ] B4: Durable TUI↔Chat handoff (generation fence + outbox), Claude/Codex first
- [ ] Checkpoint B: handoff transcript/branch preservation tests, web tests green

### Phase C — mobile pairing (web-first)
- [ ] C1: QR device pairing with short-lived signed tokens
- [ ] C2: Web Push notification bridge
- [ ] C3: Phone actions: answer, approve, start, follow PR/CI
- [ ] Checkpoint C: security checklist, token expiry tests

### Phase D — cloud sandboxes (opt-in)
- [ ] D1: Remote workspace port matching local contracts
- [ ] D2: Opt-in `barkcli serve --cloud` with explicit consent
- [ ] Checkpoint D: default local path unchanged, receipt verification against remote head

### Phase E — website rebuild (implementation this branch)
- [ ] E1: Add landing data modules for new sections (board lanes, feedback loop, agents, mobile/cloud honesty)
- [ ] E2: Rebuild homepage: hero + live board mockup, Features, Board, Feedback loop, Agents, Mobile, Cloud, Pricing, FAQ
- [ ] E3: Keep SEO/AEO assets intact (metadata, JSON-LD, sitemap, llms.txt, ai.txt, pricing.md)
- [ ] E4: Verify static export + generated facts, then merge to master

## Verification checkpoints
- `cargo test --workspace`, `npm --prefix web test -- --run`
- `PAGES_BUILD=1 npm --prefix landing-next run build`
- `npm --prefix landing-next run gen:version && gen:mcp`; no stale numbers
- `git diff` reviewed for false claims before publishing

## Notes
- Phases A–D are specified for future branches; do not half-implement them in the website branch.
- Public site labels mobile/cloud as **Planned** until their phases ship.
