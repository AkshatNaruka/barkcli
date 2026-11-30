# Implementation Plan: barkcli v1.0 — Phases 1–6 (remaining blueprint)

## Overview

Continuation of `tasks/v1-blueprint-plan.md` (Phase 0 complete and pushed on
`feat/v1-eval-foundation`). This plan covers the rest of the master blueprint:
gate integrity, universal protocol interoperability, context/graph, curated
memory, test-time scaling, and the compounding self-improvement loops.

Phase 0 exit criterion is met: `barkcli eval run` reports 3-seed pass rate,
cost/task and 95% CI for any ablation flag combination. Every subsystem below
stays feature-flagged with an explicit expiry condition (blueprint invariant #2)
and is verified with the same deterministic test discipline.

## Task list

### Phase 1 — Gate integrity & pre-execution security
- [x] Task 1.1: `barkcli-verify` crate — SHA-256 oracle pinning, scratch-test allowlist, anti-cheat lints
- [x] Task 1.2: `submit_spec_escalation` MCP tool + default-FAIL contracts + hybrid verifier ranking
- [x] Task 1.3: `barkcli-sandbox` crate — TOML policy, blocking lifecycle hooks, OS sandbox command builder
- [x] Checkpoint: verify/sandbox tests + workspace tests

### Phase 2 — Universal ACP & merge train v2
- [x] Task 2.1: `barkcli-protocol` crate — bidirectional ACP v1 client/server traits + JSON-RPC session/update + elicitation
- [x] Task 2.2: `barkcli-claims` crate — SQLite-WAL claim registry, scope-annotated DAG planner, AST ownership checks
- [x] Task 2.3: Topological merge train with integrated-HEAD re-gating and concurrent-change summary injection
- [x] Checkpoint: protocol/claims tests + workspace tests

### Phase 3 — Context engineering & code graph
- [x] Task 3.1: `barkcli-graph` crate — deterministic observation masking, cache-stable prefix layout
- [x] Task 3.2: SQLite code graph + 3 MCP localization tools + file-backed initializer
- [x] Checkpoint: graph tests + workspace tests

### Phase 4 — Earned curated memory
- [x] Task 4.1: Gate-verified strategy distiller + noise filter + atomic ACE deltas (k<=4)
- [x] Task 4.2: Held-out generalization validation command
- [x] Checkpoint: memory tests + workspace tests

### Phase 5 — Test-time scaling & meta-harness
- [ ] Task 5.1: `--mode race --on-fail-only` multi-attempt support with hybrid ranking
- [ ] Task 5.2: Offline meta-harness trace optimizer (read-only traces, human approval)
- [ ] Checkpoint: runner tests + workspace tests

### Phase 6 — Compounding loops
- [ ] Task 6.1: `barkcli optimize` Karpathy-style metric ratchet + `results.tsv`
- [ ] Task 6.2: `barkcli refine` snapshotted harness refinement + sleep-time skill factory
- [ ] Task 6.3: RL-ready message-graph `RunRecord` exporter (`barkcli eval export`)
- [ ] Final checkpoint: full workspace + web tests, README/docs parity, push

## Architecture decisions
- New subsystems are workspace crates compiled into the single `barkcli` binary.
- Deterministic enforcement in Rust; probabilistic components (evaluator, verifier) feature-flagged and measured via Phase 0 harness.
- Reuse existing primitives: `receipt/` hashes, `runtime/merge_train.rs`, `context/pack.rs`, `runtime/RunRecord` traces, `mcp.rs` registry.
- No network fetches, no live agent calls, no auto-merge of harness mutations in CI.

## Risks and mitigations
| Risk | Mitigation |
|------|------------|
| Scope very large | Ship vertical slices per phase; each checkpoint leaves all tests green |
| Heavy new deps (tree-sitter, ACP SDK) | Use minimal local implementations behind traits; add upstream SDK only if available offline |
| MCP tool changes break clients | `flat` remains default; new tools additive |
| Concurrent work in shared checkout | Commit only verified changes; never overwrite unrelated edits |
