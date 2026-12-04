# Launch Waves 1–3 — Every Feature Shipped Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** All 15 website features `shipped` in `claims.json`: every sentence on every feature page backed by code and a named test, every CLI sample output recorded from a real run, and no false claim left anywhere on the site.

**Architecture:** One task per feature slice (build the missing pieces → rewrite that page from recorded output → list code + tests in `claims.json` → flip to `shipped`), preceded by a security fix and the recorded-output tooling, followed by a site-wide sweep and a launch gate that fails the site build if any feature is not `shipped`. Evidence for every decision: `docs/research/2026-12-04-feature-claims-audit.md` (file:line per claim).

**Tech Stack:** Rust (barkcli-core, barkcli-cli, barkcli-server), React + vitest (web/), Next.js (landing-next/), node (claims check).

**Spec:** `docs/superpowers/specs/2026-12-04-launch-readiness-design.md` §2 (criteria 1, 2, 6), §4 Waves 1–3, §5.

## Global Constraints

- A feature is `shipped` only when every sentence on its page is backed by a test listed in `claims.json` (spec §5).
- No invented CLI output: outputs come from `landing-next/scripts/record-feature-outputs.sh` (spec §4 Wave 1).
- Remove unmeasured figures everywhere ("57x", "sub-ms", "100k", "instant", "zero configuration", "10 seconds", "O(1)", "100% offline/private"); benchmark numbers are labelled "measured on the barkcli repo" (spec §4 Wave 1).
- Out of scope (spec §7): Windows, Cursor dispatch, PTY, vim navigation, HTTP MCP, AST symbols, signing/notarization.
- No paid model runs; agents in tests and recordings are scripts.
- UI work follows `DESIGN.md` (graphite, no AI-vibe decoration).

## Ordering ruling

The spec orders Wave 1 (copy) before Wave 2 (build). Executing per feature slice instead (build → copy → claim) avoids rewriting each page twice; the spec's waves are all delivered by the end of this plan. Recorded in the ledger.

## Review Focus

1. A page opened in the inbuilt browser (external URL via `/api/proxy`) must not be able to call any `/api/*` route or read the token.
2. A schedule with `--cron` must never append the cron expression to the agent's intent, and a schedule's last status must read "failed" when its run failed.
3. Two branches that each add a different card to the same `.board` file must merge without a conflict once `barkcli init` has installed the merge driver; a real conflict (same card edited both sides) must still surface.
4. A drifted skill (file edited after install) must not be loaded into an agent's prompt.
5. The Codebase Brain of a non-barkcli repo must contain no barkcli-specific node.

---

### Task 1: Inbuilt browser cannot reach Bark's API (security)

**Files:** `web/src/lib/inbuiltBrowser.ts`, `web/src/components/SurfacesPanel.tsx` (~L943), `web/src/components/InspectorPane.tsx` (~L1799), `barkcli-server/src/routes/project.rs` (`browser_proxy_handler`), tests `web/src/lib/inbuiltBrowser.test.ts`, `barkcli-server/src/tests.rs`.

**Interfaces — Produces:** `export function browserSandbox(url: string): string` (external → `"allow-scripts allow-forms allow-popups"`, localhost → current set incl. `allow-same-origin`); `/api/proxy` responses carry `Content-Security-Policy: sandbox allow-scripts allow-forms allow-popups` (opaque origin even if opened top-level).

- [ ] Test (vitest): `browserSandbox("https://example.com")` lacks `allow-same-origin`; `browserSandbox("http://localhost:5173")` keeps it; both panes render the iframe `sandbox` from `browserSandbox`.
- [ ] Test (server): proxy a local test HTTP server (tokio listener on 127.0.0.1:0 serving `<html>ok</html>`); response has the CSP sandbox header and no `allow-same-origin`.
- [ ] Run both → FAIL; implement; run → PASS; commit `fix(browser): proxied pages get an opaque origin and cannot call Bark's API`.

### Task 2: Recorded outputs and the honesty checks

**Files:** create `landing-next/scripts/record-feature-outputs.sh`, `landing-next/src/lib/recorded-outputs.json`; modify `landing-next/src/lib/features.ts` (types: `cliExamples[].output` filled from the JSON at build), `landing-next/src/app/features/[slug]/page.tsx` (render outputs), `landing-next/scripts/check-claims.mjs` + `check-claims.test.mjs`.

**Interfaces — Produces:** `recorded-outputs.json` = `{ "<exact cmd>": { "output": string, "recordedAt": "YYYY-MM-DD" } }`; `check-claims` rules: (a) every `cliExamples[].cmd` starting with `barkcli ` has a recorded entry; (b) `--launch` flag fails unless every claim is `shipped`; (c) banned phrases gain the unmeasured figures above.

- [ ] Tests (node --test): fixture with a `barkcli foo` example lacking a recording → error "no recorded output for `barkcli foo`"; `--launch` with one `partial` → error; banned phrase "57x" in a fixture page → error.
- [ ] Run → FAIL; implement the script (throwaway git repo + scripted agent like `record-demo.sh`, runs each example, captures stdout+stderr, strips ANSI and temp paths to `<tmp>`), the page renderer, and the rules; run → PASS. Rule (a) is enforced per feature as each slice lands (allow-list shrinks to empty by Task 19).
- [ ] Commit `feat(site): feature pages render recorded CLI output; claims check enforces it`.

### Tasks 3–17: Feature slices

Each slice follows the same steps; the BUILD items, their tests, and the REWRITE scope come from the audit table row for that feature.

- [ ] **Step 1 — Tests first** for every BUILD item (names below); run → FAIL for the stated reason.
- [ ] **Step 2 — Implement** the BUILD items; run → PASS; package tests green.
- [ ] **Step 3 — Rewrite** the feature's `features.ts` entry (description, overview, capabilities, architecture, cliExamples) so each sentence is true; examples use commands that exist.
- [ ] **Step 4 — Record** outputs (`record-feature-outputs.sh <slug>`), check they read sensibly.
- [ ] **Step 5 — Claim**: `claims.json` entry lists every code path and every test (file + test name) that backs a sentence; `status: "shipped"`, `gap` removed; `node scripts/check-claims.mjs` passes.
- [ ] **Step 6 — Commit** `feat(<area>): <feature> shipped — <one-line user-visible change>`.

| Task | Slug | BUILD items → test names |
|---|---|---|
| 3 | collective-memory | recommendations ranked by UCB score, score printed → `recommendations_are_ranked_by_ucb_score`; manual contribution has no gate → `manual_contribution_gets_no_gate_bonus`; top-3 verified contributions in context packs → `context_pack_includes_top_verified_contributions` |
| 4 | memory | LLM refine opt-in (`memory.llm_refine`, default false) → `ingest_makes_no_llm_call_by_default`; char-safe truncate → `memory_search_truncates_unicode_without_panic`; scores in search output → `memory_search_prints_scores` |
| 5 | mind | health in overview + digest → `overview_and_digest_include_health_score`; cycle action uses `barkcli unlink` → extend `snapshot_build_from_fixture`; stale worktrees, orphaned sessions, unmergeable `bark/*` branches → `mind_reports_stale_worktrees_orphans_and_conflicts` |
| 6 | codebase-brain | curated nodes only in the barkcli repo, no fallback → `analyzer_on_foreign_repo_emits_no_barkcli_nodes`; npm/pnpm workspaces + Python packages discovered → `analyzer_discovers_js_workspaces_and_python_packages`; discovered nodes carry HEAD SHA → `discovered_nodes_carry_commit_sha` |
| 7 | real-local-agent-chat | `barkcli chat "<msg>" [--provider P] [--thread ID]` runs a read-only turn and streams it → `chat_cli_runs_a_read_only_turn` (fake provider) + `chat_cli_rejects_unknown_provider` |
| 8 | agent-queue | MCP/server task completion requires a passing gate → `mcp_task_complete_refuses_failing_gate`; failed attempts classified → `failed_attempts_are_classified` (gate_failed, timed_out, merge_conflict, agent_error, no_changes) |
| 9 | automations | `--cron` parsed (5-field) → `schedule_cron_is_parsed_not_appended`; unknown flags rejected → `schedule_add_rejects_unknown_flags`; `1d` round-trips → `every_1d_round_trips`; first run at first scheduled time → `first_run_is_not_immediate`; serve runs due schedules → `serve_runs_due_schedules`; `run` exits non-zero on failure → `run_cli_fails_when_tasks_fail` |
| 10 | skills | `skills lock --verify` + loader refuses drifted skills → `drifted_skill_is_not_loaded` / `skills_lock_verify_reports_drift`; `barkcli tools` prints MCP tool count → `tools_prints_mcp_tool_count` |
| 11 | board-traceability | `add --spec` → `add_with_spec_sets_spec_id`; `spec link-test` → `spec_link_test_shows_in_trace`; merge driver + init → `board_merge_driver_merges_concurrent_card_adds` / `board_merge_driver_surfaces_real_conflicts` / `init_installs_board_merge_driver`; `spec trace` covered by the link-test test |
| 12 | continuous-releases | `concurrency` on release.yml → assertion in `scripts/tests/test_release_workflow.py` |
| 13 | interactive-threads | dashed rail, status pill, "N files", no last-run fallback → `ThreadGutterTimeline.test.tsx` `hover shows status and file count`; P → receipt and "+" dropdown letters → `SurfacesPanel.test.tsx` `p opens evidence` / `plus menu accepts letter keys`; invented placeholder data removed → `SurfacesPanel.test.tsx` `shows no placeholder stats without data` |
| 14 | inbuilt-browser | real history → `inbuiltBrowser.test.ts` `back and forward walk history`; shared presets → `presets include 8080`; detected dev-server ports (`GET /api/dev-servers` probes common localhost ports) → server `dev_servers_lists_listening_ports`; false empty-state strings fixed |
| 15 | modern-analytics | donut from all priorities → `ReportsView.test.tsx` `donut includes every priority`; theme variables → `tooltip uses theme colors`; `report since` applied + completion rate + delivered effort → `report_since_filters_and_prints_rates` |
| 16 | quick-open | highlighted preview → `QuickOpen.test.tsx` `preview is syntax highlighted`; streaming command output (`POST /api/exec/stream`, SSE) → server `exec_stream_emits_lines_then_exit` + `CommandRunner.test.tsx` `streams output`; `path:line` opens the file → `CommandRunner.test.tsx` `failure paths are links` |
| 17 | worktree-cleanup | orphan folders with non-ignored files not removable → `orphan_with_files_is_not_removable`; copy "names each worktree and the space it frees" |

### Task 18: Site-wide copy and subpage navigation

**Files:** README.md, `landing-next/src/app/**` (compare, guides, use-cases, integrations, docs, benchmark, features index, layout), `landing-next/src/lib/{seo,usecases,integrations,comparisons,commands}.ts`, llms routes, `landing-next/src/components/home/primitives.tsx` (`SiteNav` reused).

- [ ] Fix every site-wide item in the audit (Windows, brew tap, install-app wording, ad-hoc signing, O(1), `git add .board`, CI triggers, GitHub/GitLab sync, nonexistent commands, unmeasured adjectives, offline claims, benchmark label). The banned-phrase rule from Task 2 is the test: add each removed phrase; `check-claims` passes.
- [ ] Subpage layouts render `SiteNav` (test: `landing-next` build + a node test that each top-level layout imports `SiteNav`).
- [ ] Commit `docs(site): every page states only what ships; one navigation everywhere`.

### Task 19: Launch gate

- [ ] `npm --prefix landing-next run check:claims -- --launch` passes (15/15 shipped); CI lint job runs it with `--launch`.
- [ ] README feature table and `landing-next/src/lib/features.ts` agree (spot test in check-claims: README lists no feature absent from features.ts).
- [ ] Commit `ci(site): launch gate — every feature on the site is shipped`.

### Task 20: Close

- [ ] Full verification: `cargo test --workspace`, clippy (kernel/runtime), `npm --prefix web test -- --run`, `npm --prefix landing-next run build`, bench pytest, `scripts/tests/*`.
- [ ] Push; PR #40 CI green; Mac app redeploy (desktop/web changed).
- [ ] Whole-branch review (most capable model) → one fix pass → ledger; no merge (user merges later).
