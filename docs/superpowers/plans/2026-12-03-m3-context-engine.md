# M3 — Context Engine Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (native). Same format ruling as M2: tasks list files, interfaces, exact tests; code written test-first during execution.

**Goal:** Keep the model's working context small, stable and cheap: a cache-stable prompt layout with per-provider cache adapters, cache-hit reporting, observation masking in logged epochs, LLM compaction as a logged replacement event, session handoff, and an OpenAI-compatible provider (OpenRouter / Ollama / DeepSeek chat API).

**Spec:** §5.1 (layout, pressure ladder, retrieve-don't-inject), §4.1 (providers), evidence ledger §4 (Complexity Trap masking, caching mechanics, Lost-in-the-middle/NoLiMa working-set rule), K13 (compaction event).

## Global Constraints

- **Earlier messages never change between steps** unless a logged context event (mask/compaction) says so. Nothing volatile is appended to a historical message at request time (the M2 tail-recitation is removed).
- Context rewrites happen only in **logged epochs** (`context/mask`, `compaction/summary`) so every request remains byte-reconstructable from the log (K2) and cache resets are rare and countable.
- Masking never touches the last `keep_recent_steps` steps; compaction cuts only at step boundaries (never between a tool call and its result) and at most once per step (K13).
- Thresholds live in `ContextConfig` (config keys `context.*`), defaults: `mask_trigger_tokens=60_000`, `keep_recent_steps=10`, `compact_trigger_tokens=120_000`; token estimate = bytes/4.
- Anthropic dialect sends `cache_control` breakpoints (system + moving last-message); DeepSeek dialect sends none (automatic prefix cache).
- Paid tuning runs and the multi-attempt experiment are out of scope (user: no paid work yet).

## Review Focus

1. **A long session crosses the mask threshold** — old tool outputs become placeholders in one logged epoch; the last 10 steps stay verbatim; the next request's prefix before the mask boundary is unchanged.
2. **Compaction mid-session** — the summary replaces only whole steps; the original task message survives; recovery/rebuild after compaction yields the same messages.
3. **OpenAI-compatible streaming tool calls split across chunks** (arguments deltas, multiple tool calls by index) reassemble exactly; `reasoning_content` is passed back on assistant turns with tool calls.
4. **Plan recitation** is stable across steps (logged, not request-time) and not repeated every step.
5. **Cache hit rate** is reported per run and computed only from provider usage fields.

### Task 1: Stable plan recitation (fix M2 cache bug)
**Files:** `barkcli-runtime/src/session.rs`, `tests/session.rs`.
Remove request-time plan mutation. After a step's tool results, if the plan is non-empty, was not updated this step, and ≥ `recite_every` (8) steps passed since the last recitation, append a logged `user/message` `<plan>…</plan>` (merges into the tool-result user turn).
**Tests:** `requests_are_append_only_across_steps` (request N's messages are a prefix of request N+1's, except the last message gaining content); `plan_is_recited_every_8_steps_not_every_step`; update `thinking_is_replayed_verbatim_on_next_request` to assert the plan via the tool result.

### Task 2: Cache adapters + cache-hit metric
**Files:** `provider/anthropic.rs`, `cli.rs`, `tests/provider.rs`, `tests/agent_cli.rs`.
Anthropic dialect: `cache_control: {"type":"ephemeral"}` on the system block and on the last content block of the last message. DeepSeek: none. `AgentSummary.cache_hit_rate = cached / (cached + uncached)`.
**Tests:** `anthropic_dialect_sets_cache_breakpoints`; `deepseek_dialect_sends_no_cache_control`; `summary_reports_cache_hit_rate`.

### Task 3: Observation masking epochs
**Files:** `barkcli-kernel/src/event.rs` (`CoreEvent::ContextMask{upto_seq, keep_recent_steps, reason}` kind `context/mask`), `barkcli-runtime/src/context.rs`, `history.rs`, `session.rs`.
`context::estimate_tokens(&[Message])`; `history::rebuild` applies the latest `context/mask`: tool results with event seq ≤ `upto_seq` become `"[tool output hidden to save context: N bytes from <tool>; re-run it or use fetch_spill if you need it again]"`. Session: before each request, if estimate > `mask_trigger_tokens`, compute `upto_seq` = seq of the last `step/end` older than `keep_recent_steps` steps, log `context/mask`, rebuild.
**Tests:** `mask_hides_old_results_keeps_recent`; `mask_is_logged_once_per_epoch_not_every_step`; `rebuild_is_deterministic_after_mask`; kernel decode test for `context/mask`.

### Task 4: LLM compaction event
**Files:** kernel event (`CoreEvent::CompactionSummary{upto_seq, summary, model}` kind `compaction/summary`), `context.rs`, `history.rs`, `session.rs`.
If after masking the estimate still exceeds `compact_trigger_tokens`, ask the provider (same model, no tools, effort off) for a structured summary of everything up to the cut (`step/end` boundary older than `keep_recent_steps`), log `compaction/summary`, and rebuild as: original first task message + `"Summary of earlier work:\n…"` + events after `upto_seq`. Failure to summarize ⇒ continue with masking only (logged as warning event? no — just skip).
**Tests:** `compaction_replaces_old_steps_with_summary_and_keeps_task`; `compaction_cut_is_at_step_boundary`; `compaction_failure_falls_back_to_masking`.

### Task 5: Handoff
**Files:** `session.rs`, `cli.rs` (`barkcli agent run --continue SESSION` and `--handoff SESSION`).
`--continue` appends a new turn to an existing session (history intact). `--handoff` creates a new session seeded with: original task, a compaction summary of the old session, and the current plan — the fresh-thread pattern (evidence: Amp/Anthropic long-running harness guidance).
**Tests:** `continue_appends_turn_to_existing_session`; `handoff_seeds_new_session_with_summary_and_task`.

### Task 6: OpenAI-compatible provider
**Files:** `provider/openai.rs`, `cli.rs` (`--provider openai|openrouter|ollama`, base URLs and key envs), `tests/openai_provider.rs`, `tests/common` (route `/v1/chat/completions` or `/chat/completions`).
Chat Completions streaming: messages mapping (system; user text; assistant text + `tool_calls` + `reasoning_content` from thinking; `tool` role results), tools as `{"type":"function","function":{name,description,parameters}}`, deltas `choices[0].delta.{content,reasoning_content,tool_calls[index].{id,function.{name,arguments}}}`, `finish_reason` mapping, usage incl. `prompt_cache_hit_tokens`/`prompt_tokens_details.cached_tokens`, `data: [DONE]`. Same error mapping as Anthropic.
**Tests:** `openai_streams_text_and_usage`; `openai_reassembles_parallel_tool_calls`; `openai_passes_back_reasoning_content_on_tool_turns`; `openai_maps_errors`.

### Task 7: Close M3
Docs (runtime README context section, config keys in COMMANDS.md), roadmap ticks (dev-set tuning + multi-attempt remain pending paid runs), clippy, full workspace + web + site, push, app deploy.
