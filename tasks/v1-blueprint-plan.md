# Implementation Plan: barkcli v1.0 — Phase 0 (Eval Foundation)

## Overview

Implement **Phase 0 only** of the v1.0 master blueprint: make every architectural decision measurable before any new subsystem ships as default. Source of truth is the attached `barkcli_v1_0_agent_implementation_blueprint.md`. Work happens on branch `feat/v1-eval-foundation`, separate from `master`.

This branch deliberately does **not** implement Phases 1–6 (sandbox, ACP, claims plane, graph, memory, meta-harness). Each of those is feature-flagged in the blueprint and explicitly depends on Phase 0 exit criteria.

## Architecture decisions

- **Single binary retained.** New `barkcli-eval` crate is a workspace library dragged into the existing `barkcli` binary via the CLI dispatcher; no separate executable.
- **Typed events before SQLite.** `.board/events.sqlite` uses `rusqlite` WAL; every transition is `command → pure decider → persisted event → YAML projector`, so tests await typed receipts instead of polling/sleeping.
- **Receipts are SHA-256 chained** and reuse the existing `receipt/` hashing/verification conventions rather than inventing a second trust format.
- **Frozen suite is repo-native.** 30 historical Rust/TS tasks are stored as deterministic fixtures under `benchmarks/frozen/` with git provenance, not scraped live at eval time.
- **External benchmarks are manifests + loaders**, not vendored datasets (no network dependency in CI); 10–15 synthetic tamper traps are real fixtures run in-process.
- **Ablation is configuration, not forks.** `BARK_EVAL_MATRIX`, `BARK_CONTEXT_MODE=auto|human|off`, `BARK_MCP_PROFILE=flat|planner|coder|evaluator` toggle components; `barkcli eval run` reports 3-seed pass rate, cost/task, tokens, wall-clock, and 95% CI.
- **Feature-flag + expiry:** every new subsystem carries a flag and an expiry condition in code, per blueprint invariant #2.

## Task list

### Phase A — Deterministic state foundation
- [x] Task 1: Event-sourced append-only `.board/events.sqlite` store with typed events and YAML projector (`barkcli-core`)
- [x] Task 2: SHA-256 chained typed receipts for every state transition + verification API (`barkcli-core`)

### Checkpoint A
- [ ] `cargo test -p barkcli-core` passes; replay of an event stream reproduces the same board YAML; receipt chain verifies tamper detection

### Phase B — Frozen eval runner
- [x] Task 3: `barkcli-eval` workspace crate: frozen 30-task RunRecord suite loader + fixtures (`benchmarks/frozen/`)
- [x] Task 4: 3-seed replay harness with metrics (pass_rate, variance, input/output tokens, wall_clock_s, usd_cost, steps, merge_cleanliness, 95% CI)
- [x] Task 5: `barkcli eval run` CLI command wired through `barkcli-core/src/cli.rs`, with env-var matrix flags

### Checkpoint B
- [ ] `barkcli eval run --help` works; a 3-seed run on the frozen suite prints a complete metrics table; `cargo test -p barkcli-eval` passes

### Phase C — Anchors & ablations
- [x] Task 6: `benchmarks/` manifests for extension-filtered Multi-SWE-bench Rust/TS + SWE-bench Multilingual Rust + Terminal-Bench 2.1, plus 10–15 synthetic tamper traps and `cheating_escape_rate` measurement
- [x] Task 7: Ablation flags (`BARK_CONTEXT_MODE`, `BARK_MCP_PROFILE`) + baseline A/B reporting for context mode and MCP tool count

### Checkpoint C
- [ ] `barkcli eval run --matrix` reports per-config deltas; `cargo test --workspace` and `npm --prefix web test` pass

## Risks and mitigations

| Risk | Impact | Mitigation |
|------|--------|------------|
| `rusqlite` not in dependency graph / offline build fails | High | Try adding crate; if unavailable, fall back to append-only JSONL event log behind the same `EventStore` trait and record SQLite as follow-up |
| External benchmark datasets unavailable offline | Medium | Ship manifests + deterministic local fixtures only; never fetch at eval time |
| Eval runner spawning real agents is slow/nondeterministic | High | Default `--dry-run`/fixture replay; real agent execution feature-flagged behind `BARK_EVAL_LIVE=1` |
| MCP tool profile changes break clients | Medium | `flat` remains default; profiles are opt-in via env var |
| Scope creep into Phases 1–6 | High | Strict task list; defer anything not Phase 0 to `tasks/v1-blueprint-todo.md` "Deferred" section |

## Open questions

- Should the frozen suite be 20 or 30 tasks initially? Plan assumes 30; runner must accept any count.
- USD cost model: use pricing table in `RunUsage.cost_usd` when present, otherwise 0 with a `cost_estimated` flag.

## Deferred (not in this branch)

P1-01…P1-06 (sandbox/verify), P2-01…P2-05 (ACP/claims/merge train v2), P3-01…P3-05 (context graph), P4-01…P4-04 (curated memory), P5-01…P5-02 (test-time scaling/meta-harness), P6-01…P6-02 (optimize/refine loops). See blueprint §6 backlog.
