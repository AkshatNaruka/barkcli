# M4b — Management-Layer Consolidation, Server Split, Bidirectional External Runtimes

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (native). Same format ruling as M2–M4a.

**Goal:** Remove the duplicated management code the audit found (spec §6.1), split the 11.2k-line server into route modules (§6.2), and let barkcli steer external agents that support live input (§4.7) — without changing user-visible behavior except where a duplicate disagreed with gate v2.

**Spec:** §6.1 (mgmt plugins consolidate duplicates), §6.2 (server split), §4.7 (external runtimes bidirectional), §6.3 (strangler: parity before removal). Audit evidence: ledger §7.

## Global Constraints

- Strangler rule: every consolidation keeps an existing test suite green and adds a parity test for the behavior being unified before the old path is deleted.
- No behavior change to `barkcli run`'s user-visible gate output beyond the fields gate v2 adds; any gate verdict difference is a finding to surface, not to hide.
- Server split is a pure move: route table and handler bodies unchanged; the 46 server tests are the gate.
- External runtimes: only advertise `live_input` when the provider truly accepts input after start (verified by a test against a fake CLI); unsupported providers keep the honest `delivered:false`.
- Legacy `.board/` importers are deferred to the plan that moves the server onto the kernel log (they have no consumer until then).

## Review Focus

1. A `barkcli run` gate that passed before still passes after unification (same command, same exit code ⇒ same verdict).
2. A merge-train run with a conflicting branch behaves exactly as before (conflict re-dispatch) after the duplicate train is removed.
3. Every server route still resolves after the split (route table snapshot test).
4. Steering a Claude Code run delivers the text on its stdin in stream-json form; a provider without live input still reports `delivered:false`.
5. A git helper failure (non-zero exit, missing git) returns the same error text it did in each call site.

### Task 1: one `git_out` helper
`barkcli-core/src/util/git.rs::git_out(root, args) -> Result<String>`; replace the five copies (runner, merge_train, worktree_lifecycle, gate, run_cmd). **Tests:** `git_out_returns_trimmed_stdout`, `git_out_error_includes_stderr_and_args`; workspace green.

### Task 2: delete the dead duplicate merge train
Confirm `barkcli-claims/src/merge.rs` has no callers outside its crate and is not exposed by the `barkcli claims` CLI; delete it and its tests; note in claims README. **Tests:** workspace green; `barkcli claims --help` unchanged.

### Task 3: unify gates on gate v2
`runtime/runner.rs::run_gate` and `commands/run_cmd.rs::run_gate` become thin adapters over `agent::gate::run_gate_v2` (keeping their return shapes). **Tests:** parity tests for pass / fail / timeout / missing-tool across the three entry points; existing runner_loop and cli tests green.

### Task 4: worktree module consolidation
Move `worktree_cleanup.rs` and `worktree_lifecycle.rs` under `agent/worktree/` as submodules of one `worktree` module with a single status reader. **Tests:** existing worktree tests (19) green; `status_json_read_once` unit test for the shared reader.

### Task 5: server split
Split `barkcli-server/src/lib.rs` into `routes/{project,auth,boards,agents,orchestration,memory,specs,checkpoints,bundles,git,threads,review,trust,chat,…}.rs` + `state.rs`; `lib.rs` keeps the router assembly. **Tests:** `route_table_snapshot` (sorted route list committed); 46 server tests green.

### Task 6: Claude Code live input
`ClaudeProvider` starts with `--input-format stream-json` and piped stdin; `send`/`steer` write a stream-json user message; capability `live_input: true` for Claude only. Server steer endpoint reports `delivered: true` when the running handle accepted it. **Tests:** fake `claude` script that echoes stdin lines to stdout proves delivery; codex/opencode still `live_input: false`.

### Task 7: Close M4b
Docs (AGENTS.md layout, README), roadmap, full verification, push, deploy.
