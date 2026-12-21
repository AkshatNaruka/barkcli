# Plan: MVP readiness — threads, memory, core, providers, error handling

Goal: prove every marketing-critical flow works, no small errors stop a prompt, and provider failures are actionable. Evidence only; fix defects, then re-verify.

## Audits (parallel, read-only)
- [x] Threads: create/send/build/retry/cross-project/missing-thread/stale-run/queued messages; server + web + core paths
- [x] Memory + core: project_context.md, 4-tier memory, cards/boards/plan/gate/merge, MCP tool truthfulness
- [x] Providers + errors: adapter capabilities, auth/401 handling, stream normalization, unwrap/panic hotspots, security checklist

## Verification
- [x] `cargo test --workspace` green
- [x] Web tests green
- [x] `bash scripts/check_binary_size.sh` green (14.98 MiB, MCP smoke)
- [x] `npm run app:verify` green (daemon + MCP via local app)
- [x] Live MCP checks: health, board/card CRUD, thread list, run list, memory add/search, context digest
- [x] No false claims in README/docs generated facts

## Fix + checkpoint
- [x] Fix any deterministic defect; targeted tests for each
- [x] Re-run all verification; commit/push; report findings with file:line

## Findings fixed (2026-12-09)
- Cross-project RunService now reads/writes the owning project's board; stale runs reconcile across recent roots and never interrupt waiting/needs-review.
- Queued prompts start real chat turns; missing cached threads show an error; fake offline plans on busy/auth errors no longer appear; pin bumps updated_at; failed badge derived from real events.
- Guard errors fail closed when `guard.block`; apply_plan propagates stale reads; memory_list honors tier.
- Provider raw logs are 0600 with redaction; process groups killed on interrupt; only the selected provider's keys are injected; poison-safe locks in voice/run store.
- Third-party MCP servers default off; skills.lock pins a commit SHA.
- Build-only gate verdicts are tagged V1 and cannot authorize merge; only V2/V3 pass.

## Remaining blockers (not marketing-ready)
- Server auth: **fixed** — always-token (loopback included), `/?token=` bootstrap sets HttpOnly `SameSite=Strict` cookie and redirects, `?token=` rejected on APIs, token persisted 0600 at `.board/server-token` and never printed, exec-scope routes require Bearer (cookie-only 403).
- Provider prompts: **fixed** — OpenCode and Codex prompts now go over stdin (no argv exposure); native agent summary includes `sandbox`/`sandbox_badge`, CLI prints badge; provider API keys stored in macOS Keychain when available (0600 settings fallback).
- Corrupt state: **fixed** — `storage::json_state::read_json` quarantines unreadable files to `.corrupt-<timestamp>` and returns an explicit error (brain graph rebuilds with a warning; settings migrate loudly). Memory search is now labeled lexical TF-IDF everywhere.
