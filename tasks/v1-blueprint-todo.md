# Todo: barkcli v1.0 Phase 0 — Eval Foundation

Branch: `feat/v1-eval-foundation`. Plan: `tasks/v1-blueprint-plan.md`. Do not touch `tasks/plan.md` / `tasks/todo.md` (different, still-open work).

## Task 1: Event-sourced `.board/events.sqlite` store
**Description:** Add an append-only event log in `barkcli-core` with typed events, a pure decider, and a projector to existing `*.board` YAML. WAL mode; deterministic replay.
**Acceptance criteria:**
- [ ] `EventStore` trait + SQLite implementation writes `.board/events.sqlite` in WAL mode
- [ ] Command → decider → persisted event → YAML projection is deterministic and idempotent
- [ ] Replay from empty state reproduces the same board YAML as the original transitions
**Verification:**
- [ ] `cargo test -p barkcli-core event_store` passes
- [ ] No sleeps or polling in tests; tests await typed events
**Dependencies:** None
**Files likely touched:** `barkcli-core/Cargo.toml`, `barkcli-core/src/event_sourced/*`, `barkcli-core/src/lib.rs`
**Estimated scope:** L (split if needed)

## Task 2: SHA-256 chained typed receipts
**Description:** Emit typed receipts for every state transition, chained by SHA-256, with a verification API reusing existing receipt conventions.
**Acceptance criteria:**
- [ ] Receipt includes event id, prev hash, payload hash, timestamp, and signature/hash
- [ ] Verification detects tampered payload and broken chain
- [ ] Receipt persistence is append-only under `.board/`
**Verification:**
- [ ] `cargo test -p barkcli-core receipt_chain` passes
**Dependencies:** Task 1
**Files likely touched:** `barkcli-core/src/receipt/*`, `barkcli-core/src/event_sourced/*`
**Estimated scope:** M

## Checkpoint A
- [ ] Core tests green, board YAML projection verified, receipt tamper test passes

## Task 3: `barkcli-eval` crate + frozen RunRecord suite
**Description:** Create workspace crate and 30 deterministic frozen Rust/TS task fixtures with git provenance and known-good oracles.
**Acceptance criteria:**
- [ ] `barkcli-eval` compiles as workspace member and is linked into `barkcli`
- [ ] `benchmarks/frozen/` contains 30 task manifests (Rust + TS) with oracle commands
- [ ] Suite loader validates manifests and rejects malformed entries
**Verification:**
- [ ] `cargo test -p barkcli-eval` passes
**Dependencies:** None
**Files likely touched:** `Cargo.toml`, `barkcli-eval/*`, `benchmarks/frozen/*`
**Estimated scope:** L

## Task 4: 3-seed replay harness + metrics
**Description:** Replay each config 3 seeds; log pass rate, variance, tokens, cost, wall-clock, steps, merge cleanliness, 95% CI.
**Acceptance criteria:**
- [ ] 3-seed replay emits one metric record per (task, seed)
- [ ] 95% CI computed from sample variance; deterministic on fixtures
- [ ] Live agent execution is gated behind `BARK_EVAL_LIVE=1`
**Verification:**
- [ ] `cargo test -p barkcli-eval metrics` passes with deterministic expectations
**Dependencies:** Task 3
**Files likely touched:** `barkcli-eval/src/runner.rs`, `barkcli-eval/src/metrics.rs`
**Estimated scope:** M

## Task 5: `barkcli eval run` CLI
**Description:** Wire eval command into flat CLI dispatcher with matrix flags.
**Acceptance criteria:**
- [ ] `barkcli eval run [--tasks N] [--seeds N] [--json]` works
- [ ] `BARK_EVAL_MATRIX` toggles ablation matrix reporting
- [ ] Missing/invalid flags produce actionable errors
**Verification:**
- [ ] `barkcli eval run --help` and a fixture run succeed
**Dependencies:** Task 4
**Files likely touched:** `barkcli-core/src/cli.rs`, `barkcli-eval/src/cli.rs`
**Estimated scope:** S

## Checkpoint B
- [ ] CLI works end-to-end on frozen suite; eval crate tests green

## Task 6: Multilingual manifests + adversarial tamper traps
**Description:** Add benchmark manifests (extension-filtered Multi-SWE-bench Rust/TS, SWE-bench Multilingual Rust, Terminal-Bench 2.1) and 10–15 synthetic tamper traps measuring `cheating_escape_rate`.
**Acceptance criteria:**
- [ ] Manifests declare source, filter rule, and license/provenance; no network fetch at eval time
- [ ] Tamper traps are deterministic fixtures with hidden holdout suites
- [ ] `cheating_escape_rate` reported by eval runner
**Verification:**
- [ ] `cargo test -p barkcli-eval tamper` passes
**Dependencies:** Task 4
**Files likely touched:** `benchmarks/*`, `barkcli-eval/src/tamper.rs`
**Estimated scope:** M

## Task 7: Baseline ablation flags
**Description:** Implement `BARK_CONTEXT_MODE=auto|human|off` and `BARK_MCP_PROFILE=flat|planner|coder|evaluator` and report A/B deltas.
**Acceptance criteria:**
- [ ] Context mode selects generated context, minimal human rules, or none
- [ ] MCP profiles expose 6–12 stage-scoped tools; `flat` remains default
- [ ] `barkcli eval run --matrix` reports pass rate, cost/task, tokens, wall-clock, 95% CI per config
**Verification:**
- [ ] `cargo test --workspace` and `npm --prefix web test` pass
**Dependencies:** Tasks 5, 6
**Files likely touched:** `barkcli-core/src/context_file/*`, `barkcli-core/src/mcp.rs`, `barkcli-eval/src/ablation.rs`
**Estimated scope:** L

## Checkpoint C
- [ ] Phase 0 exit criterion met: toggling any component yields 3-seed pass rate, cost/task, and 95% CI

## Deferred to later branches
P1-01…P1-06, P2-01…P2-05, P3-01…P3-05, P4-01…P4-04, P5-01…P5-02, P6-01…P6-02 (see blueprint §6).
