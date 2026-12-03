# Harness Evidence Ledger (2026-12-03)

Primary-source research backing the barkcli kernel/runtime/context/memory design.
Every rule cites a source. `[unverified]` = could not confirm in source. Network notes:
WebSearch blocked by org policy; api-docs.deepseek.com and deepseek.com/harness blocked
by corporate proxy (read via GitHub repos / OpenRouter / r.jina.ai mirror instead).

Abbreviations: **DSH** = github.com/deepseek-ai/deepseek-harness@master · **CX** =
github.com/openai/codex `codex-rs/` · **OC** = OpenCode v2 (local `ref/opencode`@32ab1f3) ·
**GS** = github.com/aaif-goose/goose `crates/oi-kit-agent`.

---

## 1. Landscape (late 2026)

| Harness | Kernel shape | Memory | Public benchmark |
|---|---|---|---|
| DSH (TS, Cordis) | everything-is-a-plugin, reversible effects, typed log | none built-in (MCP configs, off) | none (BENCHMARK.md is 231 bytes) |
| Codex CLI (Rust, 133 crates) | SQ/EQ actor, JSONL rollout + SQLite index, compile-time extensions | 2-stage idle consolidation, off by default | TB 4.1 62.1% (GPT-6.2 Astra) |
| OpenCode v2 (TS/Effect) | SQLite event table + transactional projectors, OpenAPI server | — | none |
| Goose oi-kit (Rust) | operations over persisted conversation, SQLite WAL | — | none |
| Claude Code | hooks (34 events), subagents, dynamic workflows | CLAUDE.md + auto memory | TB 4.1 65.8% (Opus 5.5) |
| Hermes Agent | bounded MEMORY.md (2,200 ch) frozen snapshot, FTS5 search | strongest memory design | none |
| Qwen Code | Arena (multi-model worktrees), /goal verifier | auto-memory | harness ablation: 7 versions 76.4–77.8% SWE-bench Verified |

Gaps nobody fills: credible open-harness benchmarks; trustworthy memory (provenance,
staleness, conflict); test-gated integration of N parallel agents; fail-closed sandbox
covering MCP/hooks (Claude Code's does not, and falls back unsandboxed); budgets enforced
across sub-agent trees; portable sessions across harnesses.

## 2. Kernel rules (from harness source)

1. **Log is the state.** Model history is derived from an append-only typed log; no parallel mutable message array. — DSH `.agents/notes/implemented/2026-06-11-event-sourced-sessions`; GS README ("behavior is a function of the persisted conversation").
2. **Model-visible ⇒ logged.** Persist request envelope (model, config, tool schemas) so any request is byte-reconstructable; prefix-cache stability falls out. — DSH note `2026-07-05-reconstructable-requests`.
3. **Durable turn/step brackets, closed end-reason set** (`completed|aborted{cause}|blocked|error|max-tokens|budget|interrupted`); `interrupted` only synthesized by crash repair. — DSH `docs/subsystems/session.md`; CX `TurnAbortReason::BudgetLimited`.
4. **One durable record per model attempt;** stream deltas ephemeral. DSH shipped a format migration to undo per-token events. — DSH note `2026-09-01-v2-embedded-assistant-streams`; OC `schema/src/session-event.ts:398-420`.
5. **Tool call durable before side effects;** on recovery orphaned calls are marked failed, never replayed ("not exactly-once"). — OC `specs/v2/session.md`.
6. **Versioned event kinds; unknown kinds refused unless `ignorable`;** plugin records in `plugin:*` namespace; immutable format generations + adjacent-step migrations. — DSH session.md; CX legacy `on-failure` alias test.
7. **Single writer per session** via owned handle + cross-process lock; no adoption heuristics (DSH's old coordinator let an external writer livelock readers). — DSH note `2026-08-27-handle-based-session-persistence`; CX `rollout/src/writer_lock.rs`.
8. **Storage never repairs;** the resuming owner appends closers. — DSH `docs/subsystems/persistence.md`.
9. **Tool pipeline:** validate → pre-policy (allow/deny/ask) → approval (absent ⇒ deny) → deny-only monotonic guards → around-dispatch (timeout) → body → post → normalize (throw ⇒ isError) → bound/spill → log result. — DSH `docs/tool-execution-pipeline.md`; OC `specs/v2/tools.md`.
10. **Sandbox-first; escalation is a separately approved retry;** report enforcement level (`full|partial`). — CX `core/src/tools/orchestrator.rs`; DSH `docs/subsystems/sandbox.md`.
11. **Typed cancellation cause;** distinguish `aborted_before_dispatch` vs `aborted`; cooperative with bounded grace, then hard-kill what the kernel owns (process groups). — DSH notes `2026-07-16-explicit-turn-cancellation`, `2026-07-19-cooperative-tool-cancellation`; CX `core/src/tasks/mod.rs` (100 ms grace).
12. **One retry owner;** adapters make exactly one attempt (SDK retries off); durable `retry` event before sleeping; failure carries `{code,status,retry_after,request_id}`. — DSH note `2026-06-21-bounded-llm-request-recovery` (2 retries, 500ms–10s, 10% jitter); OC 1+4.
13. **Compaction = bracketed replacement event** (start / summary{shadowed range, model} / end); never split a tool call from its result; ≤1 overflow compaction per step. — DSH `docs/subsystems/compaction.md`; CX `core/src/compact.rs`; GS `MAX_CONTEXT_ERROR_COMPACTIONS`.
14. **Spill oversize output:** head+tail inline + opaque locator + retrieval hint; files 0600 exclusive-create; failed spill never silently drops data. — DSH `docs/subsystems/spill.md`; OC `core/src/tool-output.ts` (2000 lines / 50 KiB); Claude Code hooks (10k chars → file).
15. **Every registration returns a disposer; unload awaits quiescence;** prefer replaying transforms over manual undo for derived catalogs. — DSH `docs/cordis-primer.md`; OC `specs/v2/catalog-config-plugin-lifecycle.md` (Option B).
16. **Security ceilings captured at session start;** extensions cannot relax them. — CX `ext/extension-api` (`ToolPolicy`, `SessionIsolation`).
17. **Live fan-out: encode once, per-subscriber bounded queue;** slow subscriber evicted, publisher never blocks. — OC `specs/v2/event-stream-architecture.md`.
18. **Wire protocol separate from in-process ops** (CX `Op` grew oneshot channels; stable contract moved to app-server v2). — CX `docs/protocol_v1.md`, `app-server-protocol/src/protocol/v2/`.
19. **SQLite row-per-event + derived tables** for queries; counters are views. DSH count-by-type 1278 ms → 10 ms. — DSH note `2026-11-25-sqlite-event-rows-and-derived-tables`; OC `core/src/event/sql.ts`.

Anti-patterns: token-sized events; duplicate trace-only events; session "adoption"
persistence; SDK-hidden retries; abandoning in-flight work on cancel; outcome-defined
approval modes (CX removed `OnFailure`); hook APIs inside the reusable kernel (GS moved
them out); mailbox team coordination (DSH froze it); per-connection re-encoding.

## 3. Rust engineering precedents

- **Plugin boundary.** Subprocess JSON-RPC over stdio is the proven path (Nushell, LSP, MCP, ACP). Nushell pins exact minor version → every release breaks plugins; use integer-major + capability handshake (ACP `docs/protocol/v1/initialization.mdx`). **Never dylibs:** Bevy deprecated dynamic plugins as "unsound" (PR #13080); Deno replaced native plugins with FFI (1.13). abi_stable last release Oct 2023, no unload. WASM (Zed, wasmtime v51) is viable later for hot pure hooks; Lapce stuck on wasmtime 14 shows upgrade drag. Helix still has no plugin system.
- **Event store.** SQLite WAL: readers don't block writer; `synchronous=NORMAL` never corrupts but may lose last commits on power loss, FULL is durable (sqlite.org/pragma.html). redb README bench: SQLite individual-txn 142/s (fsync-bound) → needs a group-commit writer actor. Zed: WAL + NORMAL, one write conn + per-thread readers (`crates/sqlez`). CX asserts bundled SQLite ≥3.54 (WAL-reset fixes). sled: README says use SQLite if reliability matters — avoid.
- **Async.** Actor = task + bounded mpsc + handle; avoid cycles of bounded channels (ryhl.io/blog/actors-with-tokio). tokio broadcast is lossy (`Lagged`). CX: submission queue bounded(512), event queue unbounded, per-turn `CancellationToken`.
- **Sandbox.** CX Linux default is bubblewrap + seccomp (Landlock now "legacy"; can't isolate unix sockets); system bwrap outside cwd preferred; `.git` re-bound read-only; seccomp blocks io_uring. macOS: `/usr/bin/sandbox-exec` by absolute path, `(deny default)` SBPL. Landlock has no hostname filtering at any ABI → network allowlist needs a proxy. birdcage archived.
- **API.** CX app-server: JSON-RPC 2.0 thread/turn/item, stdio JSONL + unix socket + ws, schemas generated via ts-rs/schemars. OC: OpenAPI 3.1, 200 ops. ACP v1 JSON-RPC stdio; v2 in beta (2026-11-23).
- **Config.** Cargo: directory walk-up, deeper wins, env beats files. DSH: ordered profile patch layers + `--dump-config`. Security: project config must not loosen sandbox/approval unless trusted (CX project trust).

## 4. Context engineering evidence

- **Degradation.** Lost in the Middle (arXiv 2307.03172): GPT-3.5 20 docs 75.8% first / 53.8% middle (< 56.1% closed-book). NoLiMa (2502.05167): 11/13 models <50% of short-context score at 32K. RULER (2404.06654): ~half of 17 models fine at 32K. Chroma Context Rot: all 18 models degrade with length; distractors compound. "Length Is Cheap, Competition Is Not" (2611.04169): neutral filler ~free; one competing value 9–110× loss. Coding-agent context rot (2607.17937): 8/10 pass at 11k chars vs 3/10 at 299k; external checklist 10/10 vs generic self-check 5/10.
- **Caching.** DeepSeek: disk cache on by default; since sliding-window attention a hit requires full match of a persisted prefix unit (units at end of user input / model output / common prefixes / fixed intervals); hit vs miss ≈ 30–50× cheaper (V4.1 Flash $0.003 vs $0.15 per M on OpenRouter listing). Anthropic: ≤4 breakpoints, tools→system→messages invalidation order, read 0.1×. OpenAI: hash of first tokens incl. tools; compaction resets reuse. Manus: one changed token invalidates downstream; append-only, deterministic JSON, mask tools don't remove.
- **Observation handling.** The Complexity Trap (2508.21433): observations ≈84% of turn tokens; masking old observations (last ~10 turns) halves cost and matches/beats LLM summarization (Qwen3-Coder 54.8 vs 53.8 vs 53.4 raw); summaries lengthen runs 13–15%. SWE-agent (2405.15793): full 18.0% vs shell-only 11.0%; 100-line viewer 18.0 vs full-file 12.7; edit+linter +3pp; summarized search 15.7 vs iterative 12.0; collapse old observations 18.0 vs full history 15.0. mini-swe-agent: bash-only, >74% SWE-bench Verified. Anthropic tools post: 25k-token response cap; concise mode ⅓ tokens; truncation must say how to continue.
- **Long tasks.** Anthropic long-running harness post: compaction alone fails; initializer + progress file + git commits + JSON feature list with pass flags + one feature per session.
- **Sub-agents.** Anthropic multi-agent research: +90.2% but ~15× tokens; poor fit for coding/shared context. Cognition: default single-threaded. Sub-agents return 1–2k summaries or file refs.

## 5. Memory evidence

- **Works:** ACE (2510.04618) +10.6% agents; incremental deltas. Dynamic Cheatsheet (2504.07952). Sleep-time compute (2504.13171) ~5× less test-time compute. Agent Workflow Memory (2409.07429) +24.6%/+51.1% rel. Reflexion 91 vs 80 HumanEval. Voyager skill library. Stratum (2610.36153): inherited memory finds root-cause file 21/24 vs 6/24 at 4.5× lower tokens. REM (2610.27377): gated, evict-after-one-exposure recall 24.9 → 27.6% at −17% cost; ungated injection did not help.
- **Fails / harms:** ACE shows full rewrite collapsed 18,282 → 122 tokens, accuracy below no-memory. Unlabelled online adaptation went −3.4 (FiNER). MemDev-Bench (2610.27524): memory breaks otherwise-solvable tasks; agents reuse without re-verification. MINJA (2503.03704): query-only memory injection 98.2% success; LLM detection caught 0/135. AgentPoison (2407.12784) >80% with <0.1% poisoned.
- **Context files:** Evaluating AGENTS.md (2602.11988): no success gain, >20% more cost; repo overviews unhelpful. Stale instruction files (2611.09802): agents follow stale guidance, none repair. 23% of repos have stale references (2606.09090). Rule drift is the top failure class (2610.32578). → directly relevant to `project_context.md`.
- **Designs:** Hermes bounded core (2,200 + 1,375 chars), over-limit writes rejected, frozen snapshot per session, FTS5 transcript search ~20 ms, write scanning for injection/exfiltration. Codex: two-stage idle consolidation, secret redaction, exclude sessions that touched MCP/web (`disable_on_external_context`), rules belong in AGENTS.md, memory is "a recall layer". Letta: git-backed MemFS, sleep-time reflection.

## 6. Benchmark evidence

- **Terminal-Bench 4.1** (v4.1.0, 2026-11-03): 66 tasks (Software 18, Science 14, ML 11, Ops 9, Security 5, Hardware 5, Media 4); agent timeout 8 h/task; separate verifier sandbox (only declared artifacts copied). Harness via Harbor `BaseInstalledAgent` (`install/configure/run`, ATIF trajectory). Submission: ≥5 trials/task, defaults only, errors score 0, LLM judge for reward hacking. Community submissions currently **closed** (`leaderboard/SUBMIT.md`) → self-publish reproducibly.
- **The number to beat:** Claude Code 2.1.311 + DeepSeek V4.1 Flash (effort max) = **38.5% ± 3.8**, pass@5 65.2%, $184.89 for 330 trials, 8.02B input tokens (7.60B cached), avg trial 5,030 s. Claude Code + V4 Pro via OpenRouter = 6.7% (likely protocol/routing issue [unverified]). DSH: no result; must run ourselves (`pip install deepseek-harness-sdk`, profile `sdk-minimal`, effort max, disable session-log upload).
- **Harness sensitivity:** TB 2.0 paper (arXiv 2601.11868 Table 2): same model, up to 17-pt spread across harnesses (Gemini 2.5 Pro: Terminus 2 32.6 vs Gemini CLI 19.6 vs OpenHands 15.7). Effort: +9 to +18 pts. Turns don't predict success (r = −0.028). Failure modes: execution errors (largest), spec disobedience, premature termination, weak verification, context loss; command error rates 9–27%. SWE-bench Verified is harness-insensitive (Qwen 1.4-pt spread) → secondary only; prefer SWE-bench-Live / Pro HARD-51 as fresh-data check.
- **DeepSeek API:** `deepseek-v4-flash` (V4.1 Flash 1017), `deepseek-v4-pro` (0813); 1M context; Anthropic-compatible `https://api.deepseek.com/anthropic`; effort `off/low/high/max`; **`reasoning_content` must be passed back on assistant turns that made tool calls**. Peak-hour pricing doubles. [Verify against api-docs.deepseek.com.]
- **Cost:** full TB 4.1 run (66×5) ≈ $185 on V4.1 Flash at ~95% cache hit; ≈ $360 at 80%; 3-harness comparison ≈ $800–1,000 incl. sandbox [sandbox cost unverified].
- **Fair protocol:** same dated model snapshot via first-party API, effort max, same dataset version, Modal, default timeouts, k=5, interleaved arms, preregistered manifest, task-level bootstrap + sign test, report pass@1/pass@5/pass^5, tokens (uncached/cached/output), cost, wall time, judge flags. Expect ≥~5 pts needed for significance. Tune on TB 2.x/3.0 or CPU set; touch 4.1 once.

## 7. barkcli current-state audit (internal)

- 768 tests pass (`cargo test --workspace`), build 43 s incremental.
- ~15 on-disk event/log formats recording overlapping facts; 8 overlapping memory-like systems (memory↔brain cycle).
- Two run pipelines (`commands/run_cmd.rs` vs `runtime/runner.rs`) with different gates, context, hooks, budget.
- No streaming tool-calling model client. `agent/agent_loop.rs` tools are fake (bash dry-run echo, empty read/search, auto-approve). External runtimes spawned with stdin null → `send`/`steer` are no-op Ok. ACP server echoes prompt. `barkcli-sandbox` builds argv only, Linux returns None, never applied to runs. `plugin/`, `threads/subagent.rs`, `threads/timeline.rs`, `commands/plugins.rs` not compiled.
- `runtime/store.rs` rewrites whole run JSON per event (incl. text deltas); `update()` mutates outside events → not replayable. Thread append is O(n) per write.
- Reusable: gate v2, merge_train, guard, checkpoint, lifecycle hooks (exit-2 veto), `util/exec.rs`, skills, history, eval, barkcli-verify, barkcli-graph indexer, `RuntimeEvent`+`apply` fold, event_sourced types.
- `max_steps: 16` default in agent_loop — incompatible with 8 h TB tasks.

---

## Appendix A — Source references

All fetched 2026-12-03 unless noted. `[proxy-blocked]` = could not be read directly from this network.

### Harness repositories & design docs
- DeepSeek Harness: https://github.com/deepseek-ai/deepseek-harness
  - Architecture: https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/architecture.md
  - Tool pipeline: https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/tool-execution-pipeline.md
  - Cordis primer: https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/cordis-primer.md
  - Subsystems (session, persistence, compaction, spill, sandbox, scope, agent-team): https://github.com/deepseek-ai/deepseek-harness/tree/master/docs/subsystems
  - Design notes: https://github.com/deepseek-ai/deepseek-harness/tree/master/.agents/notes
  - MCP memory guide: https://github.com/deepseek-ai/deepseek-harness/blob/master/docs/user/guide/mcp-memory.md
  - CLI / profiles: https://github.com/deepseek-ai/deepseek-harness/blob/master/apps/cli/README.md
  - BENCHMARK.md: https://github.com/deepseek-ai/deepseek-harness/blob/master/BENCHMARK.md
  - Site https://deepseek.com/harness `[proxy-blocked]`; docs https://deepseek-harness.github.io
  - Cordis Rust port: https://github.com/dshbox/cordis-rs · profile example: https://github.com/vjcspy/dsh-profile-config
- OpenAI Codex: https://github.com/openai/codex (`codex-rs/`: protocol, core, rollout, state, sandboxing, linux-sandbox, ext/extension-api, app-server)
  - Linux sandbox: https://raw.githubusercontent.com/openai/codex/main/codex-rs/linux-sandbox/README.md
  - App-server: https://developers.openai.com/codex/app-server
  - Sandboxing: https://learn.chatgpt.com/docs/sandboxing · Memories: https://learn.chatgpt.com/docs/customization/memories
- OpenCode: https://github.com/anomalyco/opencode (local `ref/opencode`@32ab1f3: `packages/{core,schema,protocol,server,plugin}`, `specs/v2/*`)
  - Server: https://opencode.ai/docs/server/ · Plugins: https://opencode.ai/docs/plugins/
- Goose (oi-kit): https://github.com/aaif-goose/goose
- Claude Code: https://code.claude.com/docs/en/overview · hooks https://code.claude.com/docs/en/hooks · sandboxing https://code.claude.com/docs/en/sandboxing
  - Dynamic workflows: https://claude.dev/blog/a-harness-for-every-task-dynamic-workflows-in-claude-code/
- Hermes Agent: https://github.com/NousResearch/hermes-agent · memory https://hermes-agent.nousresearch.com/docs/user-guide/features/memory
- Qwen Code: https://github.com/QwenLM/qwen-code (harness ablation: `docs/evaluation.md`)
- Kimi Code: https://github.com/MoonshotAI/kimi-code · Gemini CLI: https://github.com/google-gemini/gemini-cli
- OpenHands: https://github.com/OpenHands/OpenHands · Cline: https://github.com/cline/cline · Roo Code (archived): https://github.com/RooCodeInc/Roo-Code
- Amp context guide: https://ampcode.com/guides/context-management · Factory docs: https://docs.factory.com/
- Letta Code: https://github.com/letta-ai/letta-code · Mem0: https://github.com/mem0ai/mem0

### Benchmarks
- Terminal-Bench leaderboard: https://www.tbench.ai/leaderboard · run guide: https://www.tbench.ai/run
- Terminal-Bench repo + submission rules: https://github.com/laude-institute/terminal-bench (`leaderboard/SUBMIT.md`)
- Harbor custom agents: https://docs.harborframework.com/agents/custom-agents.md · Harbor: https://github.com/laude-institute/harbor
- Harbor Hub leaderboard API: `api.harborframework.com/functions/v1/leaderboard-read` (package `terminal-bench/terminal-bench`, `4-1-0`)
- Terminal-Bench 2.0 paper: https://arxiv.org/abs/2601.11868
- Aggregator: https://benchlm.ai/benchmarks/terminal-bench
- SWE-bench: https://www.swebench.com · https://github.com/SWE-bench/SWE-bench · SWE-bench Pro: https://labs.scale.com/leaderboard/swe_bench_pro_public
- mini-swe-agent: https://github.com/SWE-agent/mini-swe-agent

### DeepSeek API `[proxy-blocked — verify before M2]`
- Pricing: https://api-docs.deepseek.com/quick_start/pricing
- Thinking mode: https://api-docs.deepseek.com/guides/thinking_mode
- KV cache: https://api-docs.deepseek.com/guides/kv_cache
- Rate limits: https://api-docs.deepseek.com/quick_start/rate_limit
- Anthropic-compatible API: https://api-docs.deepseek.com/guides/anthropic_api

### Prompt caching
- Anthropic: https://platform.claude.com/docs/en/build-with-claude/prompt-caching
- OpenAI: https://developers.openai.com/api/docs/guides/prompt-caching

### Context engineering & harness practice
- Anthropic — Effective context engineering: https://www.anthropic.com/engineering/effective-context-engineering-for-ai-agents
- Anthropic — Context management (context editing + memory tool): https://claude.com/blog/context-management
- Anthropic — Building effective agents: https://www.anthropic.com/engineering/building-effective-agents
- Anthropic — Writing tools for agents: https://www.anthropic.com/engineering/writing-tools-for-agents
- Anthropic — Multi-agent research system: https://www.anthropic.com/engineering/multi-agent-research-system
- Anthropic — Effective harnesses for long-running agents: https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents
- Manus — Context engineering lessons: https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus
- Cognition — Don't build multi-agents: https://cognition.com/blog/dont-build-multi-agents
- Böckeler — Harness engineering: https://martinfowler.com/articles/harness-engineering.html
- Osmani — Agent harness engineering: https://addyosmani.com/blog/agent-harness-engineering/

### Papers (arXiv)
- Context degradation: Lost in the Middle https://arxiv.org/abs/2307.03172 · NoLiMa https://arxiv.org/abs/2502.05167 · RULER https://arxiv.org/abs/2404.06654 · Length Is Cheap, Competition Is Not https://arxiv.org/abs/2611.04169 · coding-agent context rot https://arxiv.org/abs/2607.17937 · classifier context rot https://arxiv.org/abs/2605.12366 · long-horizon search https://arxiv.org/abs/2606.29718 · Chroma Context Rot https://www.trychroma.com/research/context-rot
- Agent–computer interface: SWE-agent https://arxiv.org/abs/2405.15793 · Agentless https://arxiv.org/abs/2407.01489 · The Complexity Trap https://arxiv.org/abs/2508.21433
- Memory: ACE https://arxiv.org/abs/2510.04618 · Dynamic Cheatsheet https://arxiv.org/abs/2504.07952 · Sleep-time compute https://arxiv.org/abs/2504.13171 · Agent Workflow Memory https://arxiv.org/abs/2409.07429 · Mem0 https://arxiv.org/abs/2504.19413 · Zep https://arxiv.org/abs/2501.13956 · Reflexion https://arxiv.org/abs/2303.11366 · Voyager https://arxiv.org/abs/2305.16291 · MemGPT https://arxiv.org/abs/2310.08560
- Coding memory (2026 preprints): MemDev-Bench https://arxiv.org/abs/2610.27524 · REM https://arxiv.org/abs/2610.27377 · Stratum https://arxiv.org/abs/2610.36153
- Memory / context-file risks: MINJA https://arxiv.org/abs/2503.03704 · AgentPoison https://arxiv.org/abs/2407.12784 · Evaluating AGENTS.md https://arxiv.org/abs/2602.11988 · context-file two-agent ablation https://arxiv.org/abs/2607.27250 · stale instruction files https://arxiv.org/abs/2611.09802 · stale references https://arxiv.org/abs/2606.09090 · rules drift https://arxiv.org/abs/2610.32578 · malicious memory files https://arxiv.org/abs/2610.38521

### Rust engineering precedents
- Nushell plugin protocol: https://raw.githubusercontent.com/nushell/nushell.github.io/main/contributor-book/plugin_protocol_reference.md
- Zed extensions: https://zed.dev/blog/zed-decoded-extensions · https://zed.dev/blog/language-extensions-part-1
- Bevy dynamic plugins deprecation: https://github.com/bevyengine/bevy/pull/13080 · Deno native plugins → FFI: https://github.com/denoland/deno/pull/11152
- Lapce WASI plugins: https://github.com/lapce/lapce (`lapce-proxy/src/plugin/wasi.rs`) · Helix Steel PR: https://github.com/helix-editor/helix/pull/8675
- wasmtime: https://github.com/bytecodealliance/wasmtime (`docs/stability-tiers.md`) · Extism: https://github.com/extism/extism
- Actors with Tokio: https://ryhl.io/blog/actors-with-tokio/
- SQLite pragmas: https://www.sqlite.org/pragma.html · redb benchmarks: https://github.com/cberner/redb · Zed sqlez: https://github.com/zed-industries/zed (`crates/sqlez`)
- Landlock ABI: https://docs.kernel.org/userspace-api/landlock.html
- ACP spec: https://github.com/agentclientprotocol/agent-client-protocol · https://agentclientprotocol.com
- Cargo config layering: https://doc.rust-lang.org/cargo/reference/config.html

### Marketing site teardowns
- https://opencode.ai · https://ampcode.com · https://factory.com · https://www.warp.dev · https://linear.app

### Internal barkcli documents
- Rules: `AGENTS.md`, `CLAUDE.md`, `DESIGN.md`, `web/REDESIGN_T3.md`
- Prior analyses: `docs/analysis/ANALYSIS_DEEPSEEK.md`, `docs/analysis/ANALYSIS_T3CODE.md`, `docs/analysis/ANALYSIS_BARKCLI.md`, `docs/analysis/COMPETITIVE_STRATEGY.md`
- Prior plans (superseded by the v1 umbrella design where they overlap): `docs/plans/UPGRADE_EXECUTION_PLAN.md`, `docs/plans/2026-11-03-ultimate-agentic-harness.md`, `docs/plans/MANAGEMENT_LAYER_PLAN.md`, `tasks/harness-v2-plan.md`, `tasks/v1-blueprint-plan.md`, `tasks/v1-blueprint-remaining-plan.md`
