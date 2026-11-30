# benchmarks/

Phase 0 evaluation assets. Nothing here is fetched from the network at eval
time — the external suites are declarative manifests with provenance, while
`frozen/` holds deterministic, replayable RunRecord fixtures derived from real
git commits in this repository (Rust core and TypeScript web).

- `frozen/*.json` — 30 frozen tasks (15 Rust, 15 TypeScript) with commit
  provenance and a known-good oracle command.
- `multi-swe-bench-rust-ts.json`, `swe-bench-multilingual-rust.json`,
  `terminal-bench-2.1.json` — upstream manifests; extension-filtered.
- `tamper-traps.json` — 10 synthetic adversarial traps used to measure
  `cheating_escape_rate` (target 0% silent passes).

Run with `barkcli eval run --seeds 3`. Live agent execution is opt-in via
`BARK_EVAL_LIVE=1`; the default is deterministic fixture replay so CI is fast
and reproducible.
