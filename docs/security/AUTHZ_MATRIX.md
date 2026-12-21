# AuthZ Matrix — Sensitive Route Scope Registry (B5.2, design)

**Date:** 2026-11-07  
**Status:** enforced increment (2026-12-21). `auth_layer` now:
- always has a server token (explicit `--token` or generated per start, loopback included; persisted 0600 at `.board/server-token`, never printed);
- accepts `Authorization: Bearer <token>` or the HttpOnly `SameSite=Strict` `barkcli_session` cookie minted by the one-time `GET /?token=…` bootstrap redirect (which strips the query string);
- rejects `?token=` on every protected route (401);
- enforces the route-scope registry: `exec` scope (`/api/exec`, `/api/open`, git commit/push/merge/pr/assign, project init-git, hooks install) requires the **bearer token itself** — a cookie-only request gets 403;
- keeps `/api/ping` as the only public exact route and applies the Origin check on protected routes.

Per-action checks inside WS/stream handlers and multi-user remote RBAC remain future work (below).

## Proposed scopes (least privilege)
| Scope | Intent | Typical examples |
|---|---|---|
| `public` | No project data, safe for monitors | `GET /api/ping` (exact) |
| `read` | View project/board/run state, no mutations/exec | boards/cards/threads/runs read, context/code search read, reports/history, diffs/views (as applicable) |
| `operate` | Non-destructive workflow actions scoped to runs/tasks | claim/heartbeat/notes, start chat/run requests where policy allows, stop/steer/fork with audit (review) |
| `maintain` | Mutating project/review/release actions | create/update/delete cards/tasks/boards/specs, approve/merge/gate/verify, checkpoints, import/export, hooks install, project init/onboard |
| `exec` | Local command/process/git push/PR/open | `/api/exec`, `/api/open`, git commit/push/merge/pr/assign where it triggers tools, terminal/PTY (future) — **highest risk** |
| `admin` (future remote) | Token/device/policy/config changes | server config, remote device revoke, plugin permissions — not exposed today as a unified API |

## Sensitive route classification (from A2; implement as registry)

> **Rule:** default deny for unclassified sensitive mutations until explicitly scoped. Prefer allowlist per method+path pattern.

| Group | Method/Path (examples) | Proposed scope | Risk | Notes |
|---|---|---|---|---|
| Liveness | `GET /api/ping` | `public` | low | exact literal only (covered). |
| Execution | `POST /api/exec` | `exec` + explicit confirmation/policy | **critical** | cwd/root allowlist, arg policy, output/time caps, audit (B6). |
| OS open | `GET/POST /api/open` (as implemented) | `exec`/`maintain` | high | can trigger local apps/URLs; validate target. |
| Repo filesystem | `GET /api/repo/file`, `GET /api/repo/tree` | `read` (scoped to workspace root) | high | path canonicalization, symlink/traversal block (B6). |
| Git read | `GET /api/git/status`, `worktrees`, `commits`, `diff/{sha}` | `read` | med | scope to project/worktree. |
| Git mutate | `POST /api/git/commit/push/merge/pr/assign`, init | `exec`/`maintain` | **high** | protect credentials; SHA/approval integrity; no silent push/force. |
| Runs/sessions control | `POST /api/runs/{id}/stop|merge|verify|ask|answer|approve|request-changes|gate`, `/api/sessions/{id}/stop|steer|fork`, `/api/tasks/{id}/race`, plan-and-run/chat start | `operate`/`maintain` (merge/approve=`maintain`) | high | idempotent; bind approve/merge to exact revision (B4). |
| Threads/chat | `POST /api/threads*` create/messages/chat/stop/fork/delete | `operate`/`maintain` (destructive) | med/high | audit; rate/cost controls later. |
| Board/task/spec mutations | `PUT /api/board`, create/delete/import/export, task CRUD, specs edits, checkpoints restore | `maintain` | med/high | validate names/paths (`sanitize_name` patterns exist; extend). |
| Context/memory/rules mutations | clear/sync/digest writes, memory add/delete/fact, rules add | `maintain` (or `operate` for safe appends) | med | redaction/secrets handling. |
| Streams | `GET /ws`, `GET /api/threads/{id}/stream` | same as underlying data/action scope (min `read`; actions over WS need checks) | high | per-message/action authz, not just upgrade (B5). |
| Providers/hooks/config | probe/models, hooks install, config changes | `operate`/`maintain` | med | hooks install can execute scripts. |
| Review/receipt/guard/contributions | mutations/verify/link | `operate`/`maintain` | med | preserve evidence integrity. |

## Enforcement plan (B5 increments)
1. **B5.2 (done):** matrix/registry design.
2. **B5.3 (done):** central route-scope registry enforced in middleware for `exec` scope (bearer-only) and public route restriction; token always configured.
3. **B5.4 (partial):** browser bootstrap cookie exchange, no query tokens on APIs, token file 0600, no token in logs. Per-action checks inside WS/stream handlers remain to do.
4. **B5.5 (future):** per-session scopes/roles for remote/multi-user access; the single local token currently grants read/operate/maintain and, when sent as Bearer, exec.
5. **B5.6 (partial):** N5–N10 covered; remaining cross-project/WS message tests tracked in THREAT_MODEL.

## Backward compatibility
- Tokenless mode is gone in production binaries: `run()`/`run_with_shutdown` generate a token for every bind (tests may still construct `AppState { token: None }` to exercise the DNS-rebinding Host check).
- Existing single token maps to full local scope when sent as `Authorization: Bearer`; cookie-only browser sessions cannot call exec-scope routes.
- `?token=` on protected APIs is rejected; browsers exchange `GET /?token=…` once for an HttpOnly `SameSite=Strict` cookie, API clients send `Authorization: Bearer`.

## Test hooks
- Extend `test_router` to cover `/api/exec`, `/api/repo/file`, `/api/git/*` mock/guarded handlers and WS upgrade auth cases.
- Table-driven tests: `(method,path,token,origin,expected_status,scope)`.