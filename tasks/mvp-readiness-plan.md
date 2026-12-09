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
- Server auth still allows tokenless loopback and accepts `?token=`; route scopes are classified but not enforced; see security-review findings. Needs a dedicated auth redesign (cookie exchange).
- Provider prompts for opencode/codex still pass via argv (ARG_MAX/ps exposure); native sandbox badge and per-provider keychain work remain.
- Corrupt state files are still silently defaulted in several stores; memory 'semantic search' is lexical TF-IDF. Label honestly or fix before claiming semantic memory.
