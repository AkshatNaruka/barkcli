---
name: barkcli-gate-hardening
description: Rules for changing barkcli's acceptance gate and verification code (agent/gate.rs, agent/verify.rs, barkcli-verify, receipts). Use this skill whenever a task touches the gate, verification profiles, test-command detection, gate caching, verdicts, or the words "gate", "verify", "passed", "verification level" or "receipt", even if the user does not name the files. It prevents the gate from passing when nothing was actually verified.
---

# Gate hardening

barkcli's promise is "only verified work reaches the human". The gate is the proof. A gate that passes by accident is worse than no gate, because people trust it. Apply these invariants to every change.

## Invariants (never break these)
1. **Nothing verified = not passed.** An empty profile, zero tests executed, or a skipped required step yields level V0/V1, never "passed".
2. **Missing tool = failure.** Spawn errors are `ToolMissing` failures unless the step is explicitly `optional: true`.
3. **Every step has a deadline.** Use the shared deadline executor; never call `Command::output()` directly in gate code.
4. **Cache keys are content hashes.** Key on SHA-256 of worktree tree hash (including untracked files), target head, full profile JSON and tool versions. Never key on a slug.
5. **Agents cannot grade themselves.** Edits to `verify.json`, `gate.json`, CI workflows, test config, or deleted/skipped tests are protected paths: they cap the level at V1 and require human review.
6. **Verdicts are structured.** Return level, per-step evidence (command, attempts, duration, tail), reason code, baseline comparison. Free text is only a summary.

## Levels
V0 Unverified, V1 Built, V2 Tested (>=1 test ran, all passed, no new failures vs baseline), V3 Proven (V2 + sandboxed + protected paths untouched).

## Workflow
1. Read `barkcli-core/src/agent/gate.rs` and the tests at the bottom first; they encode current behaviour (one currently asserts the vacuous pass, which is the bug).
2. Write the failing test before the fix: no-test repo, missing tool, hanging step, zero tests ran, stale cache after an uncommitted change.
3. Parse runner output for "ran zero tests": `running 0 tests` (cargo), `no tests ran` (pytest), `No tests found` (jest/vitest), `[no test files]` (go).
4. Run `cargo test -p barkcli-core` and the harness eval: `cargo test -p barkcli-core --test harness_eval -- --test-threads=1`.
5. Update the receipt schema version if you add fields; keep old receipts readable.

## Done when
- A repo with no tests cannot be merged without a typed override recorded in the receipt.
- A step that sleeps longer than `timeout_secs` fails and leaves no child processes.
- The tamper-trap benchmark (`benchmarks/tamper-traps.json`) still passes.
