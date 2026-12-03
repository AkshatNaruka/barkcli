# barkcli v1 Harness — Roadmap & Tracker

- **Design (source of truth):** [`docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md`](../docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md)
- **Evidence + all references:** [`docs/research/2026-12-03-harness-evidence.md`](../docs/research/2026-12-03-harness-evidence.md)
- **Goal:** reproducible Terminal-Bench 4.1 result — barkcli + DeepSeek V4.1 Flash beats dsh and Claude Code on the same model (anchor: Claude Code 38.5% ± 3.8). Target **2027-03-03**.
- ★ = benchmark critical path. Each milestone gets its own implementation plan in `docs/superpowers/plans/` before coding.
- **Plans:** M0 → [`2026-12-03-m0-honesty-baseline.md`](../docs/superpowers/plans/2026-12-03-m0-honesty-baseline.md) · M1a → [`2026-12-03-m1a-kernel-core.md`](../docs/superpowers/plans/2026-12-03-m1a-kernel-core.md) · M1b → [`2026-12-03-m1b-kernel-services.md`](../docs/superpowers/plans/2026-12-03-m1b-kernel-services.md)

## M0 — Honesty + baseline (week 1)
- [x] Remove or honestly label fake features: agent-loop fake tools, no-op `send`/`steer`, echo ACP server, auto-approve
- [x] Delete or wire uncompiled code: `plugin/`, `threads/subagent.rs`, `threads/timeline.rs`, `commands/plugins.rs`
- [x] Claims audit (docs/claims-audit.md): every `landing-next/src/lib/features.ts` entry → real / partial / stub with code path
- [x] Claims CI: features declare code path + test id; site build fails otherwise
- [~] Harbor + Modal infra written (bench/); **pending:** verify Harbor/dsh/DeepSeek APIs + smoke test (needs API key, Modal, approval)
- [ ] **Pending approval (≈$150/arm):** baseline arms on dev set (TB 2.x/3.0 only — never 4.1 or its CPU subset): Claude Code + DeepSeek, dsh + DeepSeek
- **Exit:** dev-set baseline reproduced; claims CI live

## M1 — Kernel ★ (weeks 2–4)
- [x] `barkcli-kernel` crate: SQLite WAL event log (row per event, versioned kinds, group-commit writer, cross-process lock)
- [x] Per-subscriber bounded bus; resume-from-seq session streams (session actor that drives turns moves to M2)
- [x] Cancellation tree with typed causes (process-group kill lands with the plugin host / M2 exec)
- [x] Tool pipeline (validate → policy → approval → deny-only guards → sandboxed exec → post → bound/spill → log)
- [x] Registry with disposers; out-of-process JSON-RPC plugin host (hello + capabilities)
- [x] Retry owner; budget ledger; layered config with `config dump --origin`
- [x] Protocol types (thread/turn/item) generated to JSON Schema + TS, CI snapshot check
- **Exit:** replay, crash, cancellation, deny-only property suites pass — ✅ 2026-12-03 (barkcli-kernel 73 tests)

## M2 — Native runtime ★ (weeks 4–7)
- [x] `provider.deepseek` (Anthropic-compatible, effort, reasoning passback, cache usage) + conformance fixtures
- [x] Turn/step loop, no step cap, steer/queue inbox
- [x] Tools: bash (persistent), read (100-line), edit/write (+lint), search (summary), plan, fetch_spill
- [x] Verify-before-done turn
- [x] Sandbox: macOS Seatbelt (deny-default), Linux bwrap (unit-tested; no bwrap host here), Linux bwrap + seccomp, network allowlist proxy, fail closed
- [~] Harbor `BarkcliAgent` adapter written (UNVERIFIED); static musl build documented; `agent export` JSON (ATIF pending Harbor verification)
- **Exit:** first barkcli dev-set score — **pending approval** (code complete; mock-tested)

## M3 — Context ★ (weeks 7–9)
- [x] Append-only layout + per-provider cache adapters; cache-hit metric
- [x] Observation masking epochs, compaction event, handoff (superseded-read pruning deferred)
- [x] `provider.anthropic`, `provider.openai-compat` (OpenAI/OpenRouter/Ollama/DeepSeek chat)
- [ ] **Pending paid runs:** tuning loop on dev set; multi-attempt experiment
- **Exit:** dev-set score > Claude Code + DeepSeek; cache hit ≥ 90%

## M4 — Memory + migration (weeks 9–11, parallel)
- [x] Memory (core / episodic FTS5; procedural skills deferred), deltas, provenance + anchors, staleness checker, injection scanning, gated recall, idle consolidation
- [x] `project_context.md` lean digest (no repo overview / session list); "Living Context" copy updated
- [~] Memory benchmark harness + harm-rate metrics built; **runs pending approval**
- [~] Mgmt consolidation: one `git_out`, dead claims merge train deleted, `barkcli run` gates are adapters over gate v2 (parity-tested), worktree modules unified with one status reader ✅ (M4b); the four `verify` paths remain
- [~] ACP real (`barkcli acp`) ✅; server split ✅ (M4b: lib.rs 11.2k → 822-line router + routes/*, route-table snapshot); multi-project engine / thin clients pending
- [~] External runtimes bidirectional: Claude Code live steering over stream-json stdin ✅ (M4b); Codex/OpenCode CLIs stay one-shot (`delivered:false`). Legacy `.board/` importers deferred to the server-on-kernel-log plan
- **Exit:** memory benchmark published; existing tests green

## M5 — Proof + launch ★ (weeks 12–13)
- [ ] Preregistered manifest committed
- [ ] Frozen TB 4.1 run, three arms, k=5 (~$800–1,000)
- [ ] Publish results, trajectories, scripts
- [ ] Website launch (7-section homepage; subpages restyled) — design spec runs in parallel from M1
- **Exit:** result published with CI; site live
