# Launch Readiness — Design Spec

**Date:** 2026-12-04 · **Status:** draft for review · **Branch:** `feat/launch-readiness` (merged to `master` wave by wave)

## 1. Goal

Make barkcli ready for full marketing: **every claim on the website is true and proven in CI, and a new user can install the current version with one command and have it work.** Benchmarks stay deferred (user decision, 2026-12-04).

**Decided approach (user, 2026-12-04): "Build what matters, fix the rest."** For each of the 14 `partial` features, build the missing pieces users actually feel; rewrite claims that are hype, unmeasured or invented so the page states exactly what ships. Every feature ends `shipped` in `landing-next/src/lib/claims.json`.

## 2. Success criteria (all must hold)

1. `claims.json`: 15/15 features `shipped`, each with code paths and named tests; the claims check passes in the site build.
2. Every feature page's text matches the code: no invented CLI output (outputs are recorded by a script), no unmeasured numbers.
3. CI on `master`: every job green, including `Test (ubuntu-latest)` and `macOS app bundle`.
4. Releases: merging to `master` publishes a GitHub Release whose tag equals the version bump, with CLI binaries (macOS arm64 + x86_64, Linux x86_64 + aarch64), `Bark.dmg`, `install.sh`, `install-app.sh` and `SHA256SUMS`.
5. Install: the site's `curl … install.sh | sh` installs that release on macOS and Linux, and `barkcli --version` prints it (checked in CI on Linux and locally on macOS).
6. Website: every page uses the new navigation and tokens; README and docs match.

## 3. Evidence this design rests on

- Gap list per feature: `claims.json` `gap` fields (claims audit, 2026-11).
- Release workflow: last run 2026-11-08 failed on Windows and Linux-desktop jobs; macOS/Linux CLI builds succeeded; macOS app jobs were cancelled by fail-fast; the release job was skipped. Tags pushed by the auto-release job never start it.
- GitHub Actions docs: "events triggered by the `GITHUB_TOKEN` will not create a new workflow run… `workflow_dispatch` and `repository_dispatch` events always create workflow runs" → the auto-release job can dispatch `release.yml` with its own token.
- Recorded `barkcli run` (2026-12-03): receipts record the wrong provider; a task with no changes is counted as merged; offline planning splits a library task into Design/Backend/Frontend/Tests.
- Linux CI (2026-12-03): fixed so far — hook timeout orphaning children; terminal shell defaulting to a missing `/bin/zsh`.
- Cursor: no headless Cursor CLI is available to verify against (none installed; the docs URL redirects off cursor.com). Cursor stays probe-only.

## 4. Waves

Each wave is independently shippable: own implementation plan, TDD, full verification, merge to `master`, release.

### Wave 0 — Launch blockers
| Item | Decision |
|---|---|
| Linux CI green | Fix every remaining Linux-only failure (one test binary at a time; CI stops at the first failing crate). Make `macOS app bundle` complete instead of being cancelled. |
| Release pipeline (`continuous-releases`) | `auto_release_on_master.sh` dispatches `release.yml` via `gh workflow run` (needs `actions: write`). `release.yml`: drop Windows builds (v1 out of scope); Linux desktop app non-blocking; release job needs only CLI builds + checksums + macOS app; publish `Bark.dmg`, both install scripts, `SHA256SUMS`. Test: `scripts/tests/test_release_workflow.sh` asserts the dispatch step, the job graph and the asset list. |
| Install verified | CI job: build the release artifact layout, run `install.sh` against it in a clean Linux container, assert `barkcli --version`. Manual macOS check recorded in the plan ledger. |
| Receipt provider bug | Receipts record the backend that actually ran (`agent-cmd`, `claude`, …). Test with a scripted agent. |
| No-op merge | A task whose agent produced no commits and no diff is reported `no changes`, not `merged`, and does not count toward merges. |
| Offline planning | Heuristic intake only adds a Frontend task when the repo has web sources. *(Open gap, 2026-12-04: "a single-file intent yields one task" is not implemented — intent size is not measurable offline and the merge-train tests rely on multi-task plans.)* |

### Wave 1 — Honest copy + recorded outputs
- `scripts/record-feature-outputs.sh` runs each feature's CLI examples in a throwaway repo (scripted agent, no paid models) and writes `landing-next/src/lib/recorded-outputs.json`; feature pages render outputs from it, never hand-typed.
- Rewrite every claim listed under "Rewrite" in §5 to the exact behavior. Remove unmeasured figures ("57x token savings", "sub-ms on 100k files") everywhere (README, pages, llms.txt).
- Banned-phrase list in `check-claims.mjs` gains the disproven wording removed here.

### Wave 2 — Build the missing capabilities (grouped by subsystem; details in §5)
2a Automations · 2b Skills · 2c Board + traceability · 2d Codebase Brain + Mind · 2e Memory + collective memory · 2f Agent queue + chat CLI · 2g Web surfaces (quick open, threads, browser, analytics CLI).

### Wave 3 — Website consistency + launch
Subpages adopt `SiteNav` and the tokens; feature pages show the CI status chip and recorded outputs; README/docs sync; flip each claim to `shipped` only when its tests exist; final whole-branch review; release.

## 5. Per-feature decisions

Each feature is `shipped` only when every sentence on its page is backed by a test listed in `claims.json`.

1. **Collective memory.** *Build:* the top 3 verified contributions (highest evidence score, gate passed) are injected into context packs with their run id and score; test that a pack includes them and excludes unverified runs. *Rewrite:* stored as JSON in `.board/runs` (local, rebuildable), not Git-backed; state the evidence-score formula exactly.
2. **Real local-agent chat.** *Build:* `barkcli chat "<message>" [--provider claude|codex|opencode] [--thread ID]` streams a read-only chat turn in the terminal using the existing runtime chat path; `barkcli serve` prints the URL (and the access token on network binds). *Rewrite:* agents run over piped stdio (Claude Code with live steering), not PTY; Cursor listed as detected, not runnable.
3. **Quick open & command runner.** *Build:* syntax-highlighted preview; command runner streams output live; `path:line` in failures opens the file at that line. *Rewrite:* symbols are regex-indexed; commands run in the project root with your shell (no sandbox claim); remove vim navigation, `barkcli exec`, and the 100k-file/latency claim.
4. **Automations.** *Build:* `--cron "<5-field expr>"` alongside `--every`; due runs execute inside `barkcli serve` and the desktop app (no separate foreground loop needed); the first run happens at the first scheduled time, not immediately; a desktop notification on finish. *Rewrite:* registry is `.board/schedules.json`.
5. **Mind.** *Build:* detects stale worktrees and orphaned sessions (session marked running whose process is gone) and branches that no longer merge cleanly with the base (`git merge-tree`); `barkcli mind` prints the health score and these findings. *Rewrite:* health-score inputs listed exactly; remove "57x"; `--polish` needs a model provider.
6. **Skills.** *Build:* each skill's sha256 is re-verified on load; a mismatch refuses the skill with a clear message; `barkcli tools list` shows the MCP tool count. *Rewrite:* MCP is stdio (`barkcli mcp`); lockfile is `./skills.lock`; "pinned and verified on load" instead of tamper-proof/cryptographic wording.
7. **Board + traceability.** *Build:* a `.board` merge driver (`barkcli merge-driver %O %A %B`, three-way merge by card id; installed by `barkcli init` via `.gitattributes` and git config); a test for `spec trace`. *Rewrite:* card↔code links are suggested by the context scan; real `add` output.
8. **Agent queue.** *Build:* `--role` is honored by dispatch; failed attempts are classified (`gate_failed`, `timed_out`, `merge_conflict`, `agent_error`, `no_changes`) and shown on the task. *Rewrite:* dispatch targets are OpenCode, Claude Code, Codex, a script, or a human (no Cursor); roles listed exactly.
9. **Memory (board memory).** *Build:* search output shows each hit's score; a `disproven` entry kind records failed hypotheses so agents stop retrying them. *Rewrite:* tiers are Working / Short-term / Long-term / External; storage `.board/memory/<board>.json`; promotion by access count and age.
10. **Codebase Brain.** *Fix:* barkcli's curated services/invariants are emitted only for the barkcli repository itself; any other repo gets only discovered facts. *Build:* discovery covers Cargo workspaces, npm/pnpm workspaces and Python packages; nodes carry the commit SHA they were discovered at. *Rewrite:* remove "self-improving".
11. **Continuous releases.** See Wave 0.
12. **Interactive threads.** *Fix:* launcher entries open the surface their label names (Pull request → receipt, Device → device, Side chat → chat). *Rewrite:* the timeline is per turn (prompt, files changed, diff stats); real outputs.
13. **Inbuilt browser.** *Build:* real back/forward history; detected dev-server ports (server lists listening localhost ports among common dev ports, 8080 included). *Rewrite:* localhost loads directly in a sandboxed frame, external URLs go through `/api/proxy`; remove dev-console and auto-open claims.
14. **Modern analytics.** *Build:* `barkcli report` adds Completion Rate and Delivered Effort, matching the web view. *Rewrite:* remove the latency claim.

## 6. Testing and verification

- TDD for every build item; each claim's tests are listed in `claims.json` (the claims check fails the site build if a file or test name disappears).
- Per wave: full workspace, web, site build, bench, clippy (kernel/runtime), release-script tests; CI green on `master` after merge.
- One fresh whole-branch review per wave on the most capable model; Critical/Important fixed test-first.

## 7. Out of scope

Benchmark runs (deferred), Windows builds, Cursor dispatch, PTY sessions, vim navigation, HTTP MCP transport, AST-based symbols, code signing/notarization of the macOS app (installer clears quarantine as today).

## 8. Risks

| Risk | Mitigation |
|---|---|
| Linux CI hides more failures behind the first one | Fix crate by crate; Wave 0 exits only on a fully green run |
| Release workflow untested for months | Dry-run via `workflow_dispatch` on a pre-release tag before the real release |
| Scope creep in Wave 2 | Each item's acceptance is the sentence on its page; anything beyond goes to a later list |
| Desktop notifications differ per platform | Desktop app uses its native notification API; the web app falls back to the browser Notification API |
