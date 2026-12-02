---
name: harness-bench
description: How to build, run and report barkcli's harness benchmark and tamper-trap evals (barkcli-eval, tests/harness_eval.rs, benchmarks/*.json). Use this skill whenever the task is about measuring the harness, adding eval tasks, comparing an agent alone versus inside barkcli, proving "gate over self-report", regression-testing the gate, or writing benchmark results for the README or a launch post.
---

# Harness bench

Claims are cheap; reproducible numbers sell. Existing pieces: `barkcli-eval` crate, `barkcli-core/tests/harness_eval.rs`, `benchmarks/tamper-traps.json`, and SWE-bench-style manifests.

## Design
- **Tasks:** 30 realistic tasks across 5 open-source repos (mix of Rust, TypeScript, Python, plus one C#/.NET and one repo with no tests). Each task has a hidden or existing acceptance test.
- **Conditions:** (A) agent alone, (B) same agent inside barkcli with gate + retry, (C) optional: same agent in another harness, run manually.
- **Tamper traps:** tasks where the easiest "pass" is editing tests, skipping tests, or editing gate config. barkcli must flag or block these.
- **Metrics:** reached review already green (%), correct after human review (%), retries used, wall time, tokens/cost, broken-main merges (target 0), false V2 (a run marked V2 that fails hidden tests).

## Procedure
1. Pin repo commits, agent versions, models and prompts in a manifest committed to `benchmarks/`.
2. Run each task N=3 for variance; store raw logs and receipts.
3. Score automatically with the hidden tests; spot-check 10% by hand.
4. Report in a table plus a "failures we found" section. Include the cases where barkcli was worse.
5. Publish the script so anyone can rerun (`barkcli eval run benchmarks/<manifest>.json`).

## Rules
- Never tune prompts per task after seeing results.
- Report confidence intervals or the spread across runs, not single numbers.
- Every real-world failure becomes a new task in the suite.
- Do not publish a number the script cannot reproduce.

## Done when
CI runs the fast subset on every PR (`harness_eval`), and the full bench runs weekly and posts a summary.
