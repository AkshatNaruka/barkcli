# barkcli v1: Best-in-Class Open Agent Harness — Umbrella Design

- **Date:** 2026-12-03 · **Status:** approved in brainstorming (sections 1–5), pending written-spec review
- **Evidence:** [`docs/research/2026-12-03-harness-evidence.md`](../../research/2026-12-03-harness-evidence.md) — tags like **[K5]** refer to its §2 kernel rules; §4–§7 back context, memory, benchmark and audit claims.
- **Scope:** umbrella design. Each milestone (M0–M5) gets its own implementation plan; the website gets its own design spec with visual mockups.

---

## 1. Intent

### What the user asked for
Make barkcli the best open agentic harness — better than DeepSeek Harness (dsh) and the other
leaders — with best-in-class modular architecture, memory, "brain" and context management;
make every feature the website lists real; and ship a modern, simple, striking YC-style website.
Decisions must rest on evidence, not assumptions.

### Decisions made
| Decision | Choice |
|---|---|
| Strategy | **Native runtime + management layer.** barkcli gets its own streaming tool-calling agent; Claude Code / Codex / OpenCode become runtime plugins; worktree → gate → merge train spans all of them. |
| Success bar (3 months) | **Benchmark proof:** a reproducible Terminal-Bench 4.1 result for barkcli's native agent beating dsh and Claude Code on the same DeepSeek model. |
| First benchmark model | **DeepSeek V4.1 Flash**, effort `max`, first-party API. |
| Architecture approach | **A — Rust microkernel + plugins** (not a TS runtime, not a fork). |
| Website | **New homepage; keep subpage URLs/content**, restyled. |
| `project_context.md` | Shrink to non-obvious rules + pointers, mechanically staleness-checked; "Living Context" copy changes accordingly. |

### Positioning
barkcli remains **the management layer for AI agents** (AGENTS.md). The native runtime makes
it also a first-class harness; the board stays a projection/feature, never the product.

### Success criteria
1. TB 4.1 frozen run (66 tasks × 5 trials, defaults, preregistered manifest): barkcli + DeepSeek
   V4.1 Flash beats Claude Code + same model (public anchor **38.5% ± 3.8**) and dsh + same model,
   with a task-level bootstrap/sign test, published with trajectories and scripts.
2. Every capability on the homepage maps to a code path + test (CI-enforced).
3. Kernel property suites (replay determinism, crash recovery, cancellation, deny-only) pass;
   the existing 768 workspace tests stay green.
4. Memory benchmark published, reporting harm rate.

If (1) is not met at M3 on the dev set, we publish honest numbers rather than launch on claims.

---

## 2. Starting point (audit summary, evidence §7)

- 10 crates, ~100k LOC Rust; 768 tests green.
- No streaming tool-calling model client; `agent/agent_loop.rs` tools are fake; external runtimes
  spawned with stdin null (`send`/`steer` are no-op `Ok`); ACP server echoes; `barkcli-sandbox`
  never applied to runs; `plugin/`, `threads/subagent.rs`, `threads/timeline.rs`,
  `commands/plugins.rs` not compiled.
- ~15 on-disk event/log formats; 8 overlapping memory-like systems; two run pipelines
  (`commands/run_cmd.rs` vs `runtime/runner.rs`) with different gate/context/hooks/budget;
  3 gates, 2 merge trains, 2 claim systems, 4 verify implementations, 3 worktree modules.
- God files: `barkcli-server/src/lib.rs` 11.2k lines; `mcp.rs` `handle_tools_list` 1,669 lines;
  CLI 167-arm string match.
- Reusable: gate v2, merge_train, guard, checkpoint, lifecycle hooks, `util/exec.rs`, skills,
  history, eval, barkcli-verify, barkcli-graph, `RuntimeEvent` + `apply`, event_sourced types.

---

## 3. Architecture

```
 clients (thin)   CLI · TUI · Web · Desktop · VS Code · ACP server · MCP server · SDK
                         │  JSON-RPC 2.0 (thread/turn/item), stdio · unix socket · WebSocket
 engine           barkcli serve — headless, one per machine, many projects & sessions
                         │
 kernel           barkcli-kernel (no domain logic)
                  ├─ EventLog     SQLite WAL, row per event — sole source of truth
                  ├─ Bus          per-subscriber bounded fan-out
                  ├─ Registry     disposable registrations
                  ├─ ToolPipeline validate→policy→approval→guards→sandboxed exec→post→bound→log
                  ├─ Budget       tokens/$/wall-time across sub-agent trees
                  ├─ Cancel       typed-cause cancellation tree
                  └─ Config       layered profiles with provenance
                         │
 plugins          runtime.native · runtime.external · provider.{deepseek,anthropic,openai-compat}
                  tools.core · context · memory · sandbox · mgmt.{worktree,gate,claims,
                  merge_train,verify,receipts,checkpoint,guard}
```

### 3.1 Event log [K1, K2, K4–K8, K19]
- **Storage:** SQLite (rusqlite, upgraded; assert bundled SQLite ≥ 3.54) in WAL mode.
  Table `events(session_id TEXT, seq INTEGER, ts INTEGER, kind TEXT, ver INTEGER, payload BLOB,
  UNIQUE(session_id, seq))`. Derived tables (`llm_calls`, `tool_calls`, `runs`, `cards`, …)
  updated in the same transaction or rebuildable by replay.
- **Writer:** one writer actor per database with group commit (batch per tick); read pool for
  queries. `synchronous=NORMAL` by default; explicit durable barrier (`FULL`/checkpoint) before
  gate and merge decisions.
- **Event rules:**
  - Kinds are typed and versioned; unknown kinds are refused unless flagged `ignorable`;
    plugin-private kinds live under `plugin:<name>/…` and are always ignorable. Format
    generations are immutable with adjacent-step migrations; newer-than-build is refused.
  - Model-visible ⇒ logged: each request's envelope (provider, model, effort, tool schemas,
    rendered context hash) is an event, so any request is byte-reconstructable.
  - One durable `assistant/attempt` record per model call, embedding a compact stream; token
    deltas are ephemeral (bus only).
  - `tool/call` is durable before side effects. On resume, orphaned calls get a failed
    `tool/result`; nothing is replayed.
  - Turn/step brackets with closed end reasons: `completed | aborted{cause} | blocked |
    error{failure} | max_tokens | budget | interrupted` (`interrupted` only from crash repair).
  - Storage never repairs; the resuming owner appends closers.
  - Single writer per session: owned handle + cross-process lock file.

### 3.2 Session actor & bus [K17]
One tokio task per session with a bounded submission queue. Append to log → obtain `seq` →
publish on bus. Each subscriber has its own bounded queue; an overflowing subscriber is dropped
and resumes by reading from the log after its last `seq`. Publisher never blocks. No cycles of
bounded channels.

### 3.3 Cancellation [K11]
Tree: root → session → turn → tool (`CancellationToken::child_token`). Causes: `user | parent |
hook{reason} | budget | disposed`. Tool results distinguish `aborted_before_dispatch` vs
`aborted`. Cooperative with bounded grace, then process-group kill via `util/exec.rs`.

### 3.4 Tool pipeline [K9, K10, K14, K16]
`validate → pre-policy (allow|deny|ask) → approval (absent/unanswerable ⇒ deny) → deny-only
guards → around-dispatch (timeout) → sandboxed body → post-policy → normalize (panic/err ⇒
is_error) → bound & spill → log tool/result`.
- Sandbox-first; running unsandboxed is a separately approved escalation retry, recorded as an event.
- Enforcement level (`full|partial|none`) is reported per call; `none` refuses unless an explicit
  `--dangerously-no-sandbox` is recorded.
- Session security ceiling (tool allowlist, writable roots, network policy) captured at session
  start; plugins cannot relax it.
- Spill: head+tail inline, opaque locator + retrieval hint; files `0600`, exclusive create; a failed
  spill keeps output inline rather than dropping it.
- The same pipeline wraps built-in tools, MCP tools, out-of-process plugin tools and hooks.

### 3.5 Registry & plugins [K15]
- Every registration returns a disposer; unload awaits quiescence (unregister → cancel → await).
- **Built-in plugins:** Rust traits behind cargo features.
- **Third-party plugins:** executables speaking JSON-RPC 2.0 over stdio; MCP for tools, ACP for
  agents; `hello` handshake with integer major version + capability list (unknown capabilities
  ignored). Plugins run as sandboxed child processes in their own process group.
- **Not in v1:** dynamic libraries (never), WASM components (later, for hot pure hooks only),
  hot reload, remote runners.

### 3.6 Retry [K12]
Provider adapters make exactly one attempt (SDK retries disabled). A single retry policy reads
`{code, status, retry_after, request_id}`, appends a durable `llm/retry` event before sleeping.
Defaults: 2 retries, 500 ms–10 s exponential backoff, 10% jitter; idle-stream watchdog.

### 3.7 Budget ledger
Tokens (uncached/cached/output), USD and wall time aggregated per turn and rolled up the
sub-agent tree. Limits configurable per session/turn; exceeding ends the turn with reason
`budget`. Usage comes from provider usage fields, priced from a versioned price table.

### 3.8 Config
Layers (low → high): built-in defaults < profile < user (`~/.config/barkcli/config.toml`) <
project (`.barkcli/config.toml`, walk-up) < `BARKCLI_*` env < CLI flags. Arrays replace unless
explicit append. `barkcli config dump --origin` shows provenance. Untrusted projects cannot
loosen sandbox/approval/network settings. Replaces today's seven config sources.

### 3.9 Wire protocol [K18]
JSON-RPC 2.0 resources: `thread`, `turn`, `item`; notifications carry event `seq`; transports
stdio, unix socket, WebSocket (existing axum). Types defined once in Rust, generated to JSON
Schema + TypeScript (schemars, ts-rs), snapshots committed and checked in CI. Integer major +
capabilities + `experimental` opt-in. ACP adapter (v1; v2 when stable) for editors and for
consuming ACP agents. In-process kernel commands are separate types.

---

## 4. Native runtime, providers, tools

### 4.1 Providers
- **`provider.deepseek` (first):** Anthropic-compatible endpoint `https://api.deepseek.com/anthropic`;
  effort `off|low|high|max`; **pass `reasoning_content` back on assistant turns with tool calls**;
  log `cache_hit`/`cache_miss` tokens. Verify every parameter against api-docs.deepseek.com
  before implementation (doc access was proxy-blocked during research).
- **`provider.anthropic`**, **`provider.openai-compat`** (OpenRouter, Ollama, DeepSeek chat) next.
- Streaming, single attempt, structured failures. Shared conformance suite against recorded
  fixtures: streaming, tool calls, reasoning passback, cache usage, error mapping.
- Replaces `ai/provider.rs` (blocking, no tools).

### 4.2 Loop
Turn/step state machine (dsh-style). **No default step cap** — bounded by the budget ledger
(TB allows 8 h/task; Claude Code + DeepSeek averaged 5,030 s/trial). Inbox with `steer` (next
step boundary) and `queue` delivery. Command failures stay in context as compact records (exit
code + stderr tail).

### 4.3 Tools (fixed per session to protect prompt cache)
| Tool | Behaviour | Evidence |
|---|---|---|
| `bash` | persistent interactive shell (tmux-style); head+tail 5k+5k chars, rest spilled | TB requirement; mini-swe-agent |
| `read` | 100-line windows, ranges | SWE-agent 18.0 vs 12.7 full-file |
| `edit` / `write` | exact str-replace, absolute paths, post-edit syntax/lint check | +3 pp; Anthropic tools post |
| `search` | grep/glob returning a summary of all matches | SWE-agent 15.7 vs 12.0 iterative |
| `plan` | todo list re-recited at the context tail | checklist 10/10 vs 5/10 |
| `fetch_spill` | retrieve spilled output by locator | dsh spill |
Code-graph localization tools (§5.3) are available on demand. Web fetch exists but is off for benchmarks.

### 4.4 Verify-before-done
When the model signals completion, the harness runs a verification turn (re-read task, check
expected artifacts exist, run discoverable tests); completion is accepted only after it passes
or the budget ends. Targets TB failure modes "premature termination" and "weak verification".

### 4.5 Sub-agents
Read-only explorers only; return ≤2k-token summaries or file references; count against the
parent budget. No parallel writers within one task.

### 4.6 Multi-attempt (experiment)
pass@5 (65.2%) vs pass@1 (38.5%) shows headroom. Best-of-N with self-verification is evaluated
on the dev set in M3; adopted only if it wins within the same budget without hidden-test access.

### 4.7 External runtimes
`runtime.external` plugins move to bidirectional channels (Claude Code stream-json input, Codex
app-server, OpenCode server/ACP) so steering and approvals route through the kernel pipeline.
Anything unsupported is labelled honestly in UI and docs.

### 4.8 Benchmark adapter
Harbor `BarkcliAgent(BaseInstalledAgent)` installing a static musl binary (amd64/arm64), running
headless, reporting usage/cost, and exporting ATIF trajectories as a projection of the event log.

---

## 5. Context engine, memory, brain

### 5.1 Context engine
- **Layout:** tools → static system → frozen memory snapshot (taken at session start) →
  append-only history → volatile tail (plan, time, git status). Canonical JSON key order.
- **Per-provider cache adapter:** Anthropic explicit breakpoints (+ intermediate when a turn adds
  >20 blocks); DeepSeek strict append-only. Cache hit rate is a first-class metric.
- **Pressure ladder** (each rung rewrites prefix ⇒ applied in batched epochs at thresholds):
  1. bound outputs at write time;
  2. mask old observations beyond the last N turns (placeholder + locator) and supersede reads of
     since-edited files;
  3. hybrid LLM summary as a bracketed compaction event (never splits a tool pair; ≤1 per step);
  4. handoff to a fresh session via artifacts (progress log, plan, git) for multi-session work.
- **Retrieve, don't inject:** repo map and code graph are tools; no auto-injected overviews.
- Thresholds (N, epoch size, working-set cap) tuned per model on the dev set; working set kept
  well below advertised window.

### 5.2 Memory (one plugin; replaces memory/, brain/, mind/, graph StrategyStore)
| Tier | Content | Notes |
|---|---|---|
| Core | ≤ ~1.5k tokens: rules, preferences, gate-earned lessons | frozen per session; over-cap writes rejected until consolidated; git-tracked markdown projection |
| Episodic | the event log | FTS5 search tool `memory_search`; raw trajectories |
| Procedural | skills (agentskills.io) | created only from gate-passing runs |

Write rules: incremental deltas only (`add|patch|retire`), never wholesale rewrite; lessons only
with an execution signal (gate pass/fail, exit codes); every item carries provenance (session,
commit, date) and anchors (paths, symbols); a staleness checker retires items whose anchors no
longer resolve; write scanning for injection/exfiltration patterns; sessions that touched
external content (web/MCP) need approval to write; per-project isolation; answers disclose which
memory items were used.

Recall rules: episodic detail recalled only on struggle signals (repeated failures), evicted after
one use. Consolidation: idle-time, two-stage (per-session extract → global merge) on a cheap model.

### 5.3 Brain
`barkcli-graph` code graph = structural knowledge for localization tools (find root-cause files).
The 3D Orbit / 2D Flow views visualize it. Not injected into context.

### 5.4 `project_context.md`
Becomes a small projection: non-obvious rules + pointers, anchors checked mechanically, stale
items flagged/removed. No auto-generated repo overview. Its value is measured by the memory
benchmark (with/without arm). Website "Living Context" copy updated to match.

### 5.5 Memory benchmark
Arms: none · core only · archive search · gated recall · ± context file. Metrics: resolve rate,
**harm rate** (passes without memory, fails with), localization accuracy, stale-memory
follow/repair rate, injection success, steps/tokens/cost/cache-hit. Built on temporally valid
repo histories with relevant, irrelevant, stale and adversarial memories.

---

## 6. Management layer, clients, migration

### 6.1 Management plugins
| Plugin | Consolidates |
|---|---|
| `mgmt.worktree` | `agent/worktree.rs`, `worktree_cleanup.rs`, `worktree_lifecycle.rs` |
| `mgmt.gate` | gate v2 (`agent/gate.rs`); old `run_cmd` gate deleted |
| `mgmt.claims` | `barkcli-claims` + `agent/queue.rs` leases |
| `mgmt.merge_train` | `runtime/merge_train.rs` + `barkcli-claims/src/merge.rs` |
| `mgmt.verify` | `agent/verify.rs`, `harness/verify.rs`, `barkcli-verify` (+ gate verify) |
| `mgmt.receipts` / `checkpoint` / `guard` | reused |
Board, threads, timeline, analytics, mind and `project_context.md` are projections of the log.

### 6.2 Clients
- `barkcli-server`: split `lib.rs` into route modules over the engine API; remove cwd-global
  state (explicit project handles) so one engine serves many projects.
- MCP server: tool list generated from the registry (deletes `handle_tools_list`).
- CLI: clap subcommands as an engine client (replaces the 167-arm match).
- Web, desktop, TUI, VS Code: typed clients via generated TS types.
- ACP server drives the native runtime.

### 6.3 Migration (strangler)
1. Kernel lands behind a cargo feature + runtime flag.
2. Read-only importers convert each legacy `.board/` format into the log on first open; originals
   backed up, never modified.
3. Move paths one at a time: native runtime (new) → web run pipeline → `barkcli run`. Remove an
   old path only after parity tests pass.
4. **First PR (M0):** remove or honestly label fake features — agent-loop fake tools,
   no-op `send`/`steer`, echo ACP server, uncompiled `plugin/` etc.

### 6.4 Deletions
`plugin/` (uncompiled), `runtime/trace.rs` (no callers), dead `orchestra/` selection/discovery,
`event_sourced/` after its types move into the kernel, `harness/record.rs` after pipeline unification.

---

## 7. Error handling (cross-cutting)
- No panics in kernel/plugins on input paths (`rust-no-panic` skill); errors become typed events.
- Tool errors ⇒ `is_error` results, never crashes; provider failures ⇒ structured `LlmFailure`.
- Crash recovery via closers (§3.1); spill failure keeps output inline; sandbox unavailability
  fails closed.
- Plugin process death ⇒ its registrations disposed, in-flight calls get failed results, event logged.

## 8. Testing & verification
- **Kernel:** property tests — replay(events) == projections; crash tests (`kill -9` mid-write,
  torn-tail recovery); single-writer/many-reader concurrency; cancellation leaves no orphan
  processes; schema-migration round trips.
- **Pipeline:** property test that deny-only guards never convert deny → allow; sandbox escape
  suite (fs outside roots, network, `.git` writes, io_uring) proving fail-closed.
- **Providers:** conformance suite on recorded fixtures.
- **Bench CI:** nightly capped TB 2.x/CPU subset; regression gate on score, cost, cache-hit rate.
- **Claims CI:** each `landing-next/src/lib/features.ts` entry declares a code path + test id;
  website build fails otherwise.
- Existing 768 tests stay green; `npm --prefix web test -- --run` and
  `npm --prefix landing-next run build` per CLAUDE.md.

## 9. Benchmark protocol
- Model: dated DeepSeek V4.1 Flash snapshot via first-party API; effort `max`; no web search.
- Dataset: tune only on TB 2.x/3.0 (`terminal-bench-cpu@4.1.0` overlaps 4.1 and is excluded); run `terminal-bench@4.1.0` **once**.
- Arms: barkcli · Claude Code (Harbor `claude-code`, `ANTHROPIC_BASE_URL` → DeepSeek, all model
  slots = same ID) · dsh (`deepseek-harness-sdk`, profile `sdk-minimal`, effort max, session-log
  upload disabled). Interleaved in time; Modal; default timeouts; k = 5.
- Preregistered manifest committed before the run; errors score 0; one infra-rerun rule for all arms.
- Report pass@1, pass@5, pass^5, task-level bootstrap CI + sign test, tokens (uncached/cached/
  output), list-price cost, wall time, reward-hacking judge flags. Expect ≥ ~5 pts needed.
- Leaderboard community submissions are closed → self-publish trajectories (Harbor Hub upload)
  + scripts. Budget ≈ $800–1,000 for the frozen run.

## 10. Website
Principles: plain category H1 + one-line subhead; one type family; graphite near-mono palette
with one accent (DESIGN.md: no purple, no AI-vibe decoration); real product/live data as hero;
copyable install under CTA; proof as hard numbers; one `[ fig. 1 ]` diagram.

Homepage (7 sections, replacing 14):
1. Hero — category H1, management-layer subhead, `curl … | sh`, GitHub/Docs; visual = replay of
   a real recorded barkcli session (turn/step/tool timeline).
2. Proof — barkcli vs dsh vs Claude Code on DeepSeek V4.1 Flash with CI, cost, cache hit; links
   to manifest/trajectories. Before the frozen run: methodology + labelled nightly numbers only.
3. `[ fig. 1 ]` — interactive kernel + plugins diagram.
4. Management layer — intent → plan → worktree → gate → merge train from real data.
5. Memory you can trust — provenance, staleness, harm-rate result.
6. Capability grid — only claims-CI-verified entries.
7. Install + footer.

Subpages (`/features`, `/compare`, `/benchmark`, `/guides`, `/use-cases`, `/integrations`, docs)
keep URLs/content, restyled. Visual design detailed in a separate website spec (with mockups).

## 11. Roadmap (target 2027-03-03)
| Milestone | Weeks | Scope | Exit criterion |
|---|---|---|---|
| **M0** Honesty + baseline | 1 | remove/label fakes; claims audit + claims CI; Harbor infra; Claude Code + DeepSeek and dsh on dev set | dev-set baseline reproduced; claims CI live |
| **M1** Kernel ★ | 2–4 | event log, session actor, bus, cancellation, tool pipeline, registry, config, budget, protocol types | kernel property suites pass |
| **M2** Runtime ★ | 4–7 | DeepSeek provider, tools, sandbox (Seatbelt, bwrap+seccomp, proxy), loop, verify-before-done, Harbor adapter | first barkcli dev-set score |
| **M3** Context ★ | 7–9 | layout/cache adapters, masking, compaction, handoff; Anthropic + openai-compat providers; tuning loop; multi-attempt experiment | dev-set score > Claude Code + DeepSeek; cache hit ≥ 90% |
| **M4** Memory + migration | 9–11 (parallel) | memory plugin + benchmark; mgmt consolidation; server split; importers; external runtimes bidirectional | memory benchmark published; 768 tests green |
| **M5** Proof + launch ★ | 12–13 | frozen TB 4.1 three-arm run; publish; website launch | result published with CI; site live |
Website design runs in parallel from M1. ★ = benchmark critical path.

## 12. Risks
| Risk | Mitigation |
|---|---|
| Aggressive schedule | M4 off critical path; benchmark needs only M1–M3 |
| barkcli doesn't win | decided at M3 on dev set; publish honest results regardless |
| Pipeline unification changes user-visible behaviour | parity tests per path; flag-gated rollout |
| Migrating ~15 legacy formats | read-only importers; originals backed up |
| DeepSeek API details unverified (proxy-blocked) | verify against official docs before M2 coding; conformance fixtures |
| Sandbox platform gaps (Seatbelt deprecation, user-namespace-less distros) | fail closed; report enforcement level |
| Benchmark/sandbox spend | ~$1k frozen run; nightly subset capped; Modal costs to confirm |
| Memory poisoning | untrusted-input rules (§5.2); injection metric in memory benchmark |

## 13. Out of scope for v1
WASM plugins, hot reload, remote/cloud runners, multi-user hosted service, Windows sandbox,
`barkcli-ios/` (frozen per AGENTS.md).

## 14. Related documents
- **Evidence & full source list:** `docs/research/2026-12-03-harness-evidence.md` (Appendix A)
- **Milestone tracker:** `tasks/harness-v1-roadmap.md`
- **Rules this design must follow:** `AGENTS.md` (positioning, macOS app, docs/website sync), `CLAUDE.md`, `DESIGN.md` + `web/REDESIGN_T3.md` (all UI/website work)
- **Prior analyses (inputs):** `docs/analysis/ANALYSIS_DEEPSEEK.md`, `ANALYSIS_T3CODE.md`, `ANALYSIS_BARKCLI.md`, `COMPETITIVE_STRATEGY.md`
- **Prior plans superseded where they overlap:** `docs/plans/UPGRADE_EXECUTION_PLAN.md`, `docs/plans/2026-11-03-ultimate-agentic-harness.md`, `tasks/harness-v2-plan.md`, `tasks/v1-blueprint-plan.md`, `tasks/v1-blueprint-remaining-plan.md`. Their completed work (gate v2, barkcli-verify, -sandbox, -protocol, -claims, -graph, -eval, merge train) is the reuse base listed in §2; this spec governs where they conflict.
