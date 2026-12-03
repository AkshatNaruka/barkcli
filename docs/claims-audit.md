# Website claims audit

- **Date:** 2026-12-03 · **Commit audited:** `2441759` · **Enforced by:** `landing-next/scripts/check-claims.mjs` (runs before every site build) against `landing-next/src/lib/claims.json`.
- **Method:** every concrete claim in `landing-next/src/lib/features.ts` (description, capabilities, CLI examples and their outputs, architecture) checked against code; CLI examples run in a scratch repo; tests located by exact name.
- **Result:** 1 shipped · 14 partial · 0 planned. Overclaiming copy was rewritten or removed in the same change; invented CLI sample outputs were removed.

| slug | status | verified | not verified (now removed or reworded) |
|---|---|---|---|
| collective-memory | partial | run graph, parent edges, self-verification rejected, evidence score, neglected/contested, UCB, `analyze`/`contribute` | "Git-backed" (`.board/` is gitignored by `init`), YAML nodes in `.board/memory/`, diff-size/peer-review scoring, auto-injection into agent context, sample outputs |
| real-local-agent-chat | partial | read-only plan-mode chat, stream-json/tool normalization, Build = worktree + gate | PTY sessions (one-shot piped stdio), `barkcli chat` (does not exist), Cursor runs (probe-only) |
| quick-open | partial | ⌘P / ⌘⇧R, file preview, discovered commands | syntax highlighting, AST symbols (regex), clickable failure links, vim navigation, sandboxed/streaming exec, sub-ms at 100k files, `barkcli exec` |
| automations | partial | `--every`, runs `barkcli run --yes`, web list + run-due | `--cron`, `automations.json` (it is `schedules.json`), background daemon, desktop notifications |
| mind | partial | snapshot/digest, blockers, stale cards, next actions, project_context.md, agent-file wiring | stale worktrees/orphaned sessions/conflicting branches, "57× token savings" as a feature claim, CLI health score |
| skills | partial | builtin skills, git install + sha256 in `skills.lock`, MCP over stdio, toolchain detection | JSON-RPC HTTP MCP, `.board/skills.lock`, "tamper-proof"/"cryptographically verified" (sha256 never re-verified on load) |
| board-traceability | partial | YAML `*.board`, spec_id, `spec trace/coverage/link-code` | conflict-free concurrent merges (no merge driver), bi-directional symbol sync |
| agent-queue | partial | claim leases, parallel pool, merge train with conflict re-dispatch, retry diagnostics | Cursor dispatch, `--role builder`, Tester/Verifier roles, failure-mode classification |
| memory | partial | hybrid BM25 + TF-IDF, 4 tiers, offline | Ephemeral/Session tiers (actual: Working/Short-term/Long-term/External), failure memory, verification-based promotion |
| codebase-brain | partial | 2D/3D UI, stats/graph CLI, invariants injected into packs | self-improving, discovery of services/APIs/models (hardcoded barkcli entries), commit provenance, Antigravity |
| continuous-releases | partial | patch bump + tag + notes on master, release.yml matrix | automatic build/publish (tag pushed with GITHUB_TOKEN does not trigger release.yml; latest GitHub Release v0.4.66) |
| interactive-threads | partial | dashed timeline + hover, launcher letters, tabs, multi-turn stream | per-tool-step inspection, PR/Device/Side-chat surfaces |
| inbuilt-browser | partial | iframe surface, URL bar, reload, external proxy | forward/back, dev console, port auto-detection, loopback proxying |
| modern-analytics | partial | gradients, All/Cards/Effort, tooltips, donut (tested) | `barkcli report` sample output, sub-millisecond claim |
| worktree-cleanup | shipped | all claims (server + UI + tests) | — |

## Bugs found during the audit (not fixed here)

1. **Release pipeline:** auto-release pushes tags with `GITHUB_TOKEN`, which does not trigger `release.yml`; v0.4.67–v0.4.72 have no GitHub Release.
2. **Codebase Brain:** `brain/analyzer.rs` emits barkcli's own services/invariants for any repository.
3. **Surface launcher:** clicking "Pull request" opens the receipt pane but the `P` key opens the plan pane (`web/src/shell/SurfacesPanel.tsx`).
