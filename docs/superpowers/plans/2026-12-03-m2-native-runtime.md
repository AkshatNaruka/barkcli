# M2 — Native Runtime Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (chosen: native/inline). Steps use checkbox (`- [ ]`) syntax.

**Goal:** barkcli runs its own coding agent: a streaming DeepSeek/Anthropic-format model client, a fixed evidence-backed tool set, an OS sandbox, and a turn/step loop with verify-before-done — all recorded in the kernel event log — reachable headless via `barkcli agent run`.

**Architecture:** New crate `barkcli-runtime` (depends on `barkcli-kernel`; the kernel stays domain-free). `provider` speaks the Anthropic Messages streaming protocol (DeepSeek exposes it at `https://api.deepseek.com/anthropic`); `tools` implement `barkcli_kernel::tool::Tool`; `sandbox` implements `barkcli_kernel::pipeline::Sandbox` and wraps commands; `session` drives turns through `ToolPipeline` and `LogWriter`, rebuilding model-visible history from the log. No live API calls in tests: a local axum mock server replays scripted SSE.

**Tech Stack:** Rust 2021, tokio, reqwest 0.13 (rustls, stream), futures-util, ignore + regex (search), serde_json; dev: axum 0.8, tempfile.

**Spec:** `docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md` §4 (all), §3.4, §3.6, §3.7, §7, §8. Evidence: ledger §4 (tool design), §6 (benchmark/DeepSeek).

## Global Constraints

- Kernel invariants apply: model-visible ⇒ logged; one `assistant/attempt` per model call carrying the full content blocks (text, thinking+signature, tool_use) so history is byte-reconstructable; `tool/call` durable before side effects; no per-token events.
- Provider makes exactly one attempt; `RetryPolicy` (kernel) owns retries and an `llm/retry` event precedes each sleep.
- Thinking blocks (with signatures) from assistant turns that made tool calls are passed back verbatim (DeepSeek `reasoning_content` rule expressed in Anthropic format).
- No default step cap; turns end on model `end_turn` (after verify-before-done), budget exhaustion, cancellation, or error.
- Tool set is fixed per session (cache stability): `bash`, `read`, `edit`, `write`, `search`, `plan`, `fetch_spill`.
- `read` defaults to 100-line windows; `edit` requires absolute paths and a unique exact match, then runs a syntax check when a checker exists for the file type; `search` returns a summary of all matches (counts per file + capped lines), never an iterator.
- `bash` is a persistent shell per session (cwd/env persist between calls); output bounded head+tail 5k+5k chars, rest spilled.
- Sandbox: macOS `/usr/bin/sandbox-exec` (absolute path) with deny-default writes outside writable roots and network off unless allowed; Linux bwrap command builder; unavailable ⇒ `Enforcement::None` (pipeline refuses unless authorized).
- DeepSeek-specific parameters (effort encoding) are **unverified** (proxy-blocked docs) — isolated in one `Dialect` enum so a correction is one place.
- No `unwrap/expect/panic!` in non-test code. `cargo test --workspace` stays green. Commits end with the Co-Authored-By trailer.

## Ruling for this plan's format

Executor is the plan author (native execution chosen by the user). Tasks list files, interfaces, exact test names and assertions, and commands; code is written test-first during execution rather than pre-pasted here. Cost if wrong: less reviewable plan text; mitigated by TDD per task and the final whole-branch review.

## Review Focus

1. **The model streams a tool call whose JSON arguments arrive split across many `input_json_delta` events** — arguments must be reassembled exactly; malformed JSON becomes an error tool result, not a crash.
2. **An assistant turn with thinking + tool_use is replayed on the next request** — thinking blocks and signatures must be passed back unchanged and in order.
3. **The bash tool runs a command that never exits or prints 10 MB** — timeout/cancel kills the process group; output is bounded and spilled; the shell is usable afterwards (restarted if needed).
4. **The model says it is done without having verified** — exactly one verify-before-done nudge is injected; a second end_turn is accepted.
5. **A write outside the worktree under the macOS sandbox** — denied by the OS; the tool returns the error; the log records it.

---

### Task 1: Crate scaffold + model types + Anthropic-format SSE streaming client
**Files:** `barkcli-runtime/{Cargo.toml,src/lib.rs,src/model.rs,src/provider/mod.rs,src/provider/anthropic.rs,src/provider/sse.rs}`, `tests/provider.rs`, workspace `Cargo.toml`.
**Interfaces:** `model::{Role, ContentBlock{Text{text}, Thinking{thinking,signature}, ToolUse{id,name,input}, ToolResult{tool_use_id,content,is_error}}, Message{role,content}, ToolSpec{name,description,input_schema}, Effort{Off,Low,High,Max}, ModelRequest{model,system,messages,tools,max_tokens,effort}, StopReason{EndTurn,ToolUse,MaxTokens,Refusal,Other(String)}, ModelResponse{request_id,content,stop_reason,usage}}`; `provider::{Provider trait: async fn complete(&self, req:&ModelRequest, on_delta:&mut (dyn FnMut(Delta)+Send)) -> Result<ModelResponse, LlmFailure>}`; `provider::anthropic::{AnthropicProvider::new(base_url, api_key, dialect), Dialect{Anthropic, DeepSeek}}`.
**Tests (mock axum server replaying SSE):**
- `streams_text_and_usage` — text deltas concatenated; usage maps `input_tokens`, `cache_read_input_tokens`→`input_cached`, `output_tokens`; `request_id` from `message_start.message.id`.
- `reassembles_tool_use_json_across_deltas` — 3 `input_json_delta` chunks → `ToolUse.input == {"path":"/tmp/x","n":2}`; stop_reason ToolUse.
- `preserves_thinking_and_signature` — thinking_delta + signature_delta → `Thinking{thinking, signature}` in order before tool_use.
- `request_body_shape` — server captures body: `stream:true`, `tools[].input_schema`, system as blocks, assistant thinking blocks passed back; DeepSeek dialect sends `output_config.effort:"max"`; Anthropic dialect sends `thinking.budget_tokens`; Effort::Off ⇒ `thinking.type:"disabled"`.
- `maps_http_errors` — 429 + `retry-after: 3` ⇒ `FailureCode::RateLimited, retry_after_ms:3000`; 529/503 ⇒ Overloaded; 401 ⇒ Auth; 400 with "prompt is too long" ⇒ ContextOverflow; SSE `error` event ⇒ Overloaded/Other.
- `malformed_tool_json_is_error_not_panic` — invalid partial JSON ⇒ `ToolUse.input = {"__invalid_json": "<raw>"}` and the session later returns an error tool result.
**Commands:** `cargo test -p barkcli-runtime --test provider`.

### Task 2: Event model extension for byte-reconstructable history
**Files:** `barkcli-kernel/src/event.rs` (+ kernel tests), `barkcli-runtime/src/history.rs`.
**Interfaces:** `CoreEvent::AssistantAttempt` gains `content: serde_json::Value` (full blocks) and `stop_reason: Option<String>`; new `CoreEvent::RequestHeader{model, effort, system_hash, tools_hash}` kind `request/header`. `history::rebuild(events:&[Event]) -> Result<Vec<Message>>` (user/message → user text; assistant/attempt → assistant blocks; tool/result → user tool_result blocks, consecutive results merged into one user message; ignorable/unknown-to-history events skipped).
**Tests:** `assistant_attempt_round_trips_blocks`; `rebuild_interleaves_tool_results_in_one_user_message`; `rebuild_preserves_thinking_signature_bytes`; protocol schema snapshot unchanged (kernel protocol types untouched).

### Task 3: OS sandbox
**Files:** `barkcli-runtime/src/sandbox.rs`.
**Interfaces:** `SandboxPolicy{writable_roots: Vec<PathBuf>, network: bool}`; `OsSandbox::detect(policy) -> OsSandbox` implementing kernel `Sandbox` (`Full` when `/usr/bin/sandbox-exec` (macOS) or `bwrap` (Linux) exists, else `None`); `OsSandbox::wrap(&self, argv:&[String]) -> Vec<String>`; `seatbelt_profile(policy) -> String`; `bwrap_args(policy, argv) -> Vec<String>`.
**Tests:** `seatbelt_profile_denies_writes_outside_roots` (string assertions); `bwrap_args_bind_roots_and_unshare_net`; `#[cfg(target_os="macos")] sandboxed_write_outside_root_fails_inside_succeeds` (real sandbox-exec run); `#[cfg(target_os="macos")] sandboxed_network_is_denied` (`/usr/bin/nc -z -w1 1.1.1.1 80` or `curl` fails); `unavailable_sandbox_reports_none`.

### Task 4: Persistent bash tool
**Files:** `barkcli-runtime/src/tools/{mod.rs,bash.rs}`.
**Interfaces:** `BashTool::new(cwd, sandbox: Arc<OsSandbox>, spill-free; bounding done by pipeline)`; JSON args `{command: string, timeout_secs?: u64, restart?: bool}`; implements `Tool`. Persistent `bash --noprofile --norc` child in its own process group (wrapped by the sandbox), commands delimited by a random sentinel that also captures `$?`; head+tail 5k+5k output bounding inside the tool.
**Tests:** `cwd_and_env_persist_between_calls`; `exit_code_is_reported`; `timeout_kills_and_shell_restarts` (sleep 30 with timeout 1 ⇒ error; next call works); `cancel_kills_running_command`; `huge_output_is_bounded_head_tail`; `stderr_is_captured`.

### Task 5: read / write / edit / search / plan / fetch_spill tools
**Files:** `barkcli-runtime/src/tools/{fs.rs,search.rs,plan.rs,spill.rs}`.
**Interfaces:** `ReadTool{root}` args `{path, offset?:1-based line, limit?:default 100}` → numbered lines + "(lines a-b of N)" footer; `WriteTool` `{path, content}`; `EditTool` `{path, old_string, new_string, replace_all?}`; all require absolute paths inside the workspace root (else error); `EditTool` post-check: `.json`/`.toml`/`.yaml|.yml` parsed, `.py` via `python3 -m py_compile` if present, `.js/.mjs` via `node --check` if present; failure ⇒ edit is kept but result is_error with the checker message (agent must fix). `SearchTool{root}` `{pattern, path?, glob?}` regex over gitignore-aware walk → "N matches in M files" + per-file counts + first 50 lines `path:line: text`. `PlanTool` `{items:[{text,status}]}` stores plan in shared `PlanState`; `PlanState::render()` used by the session to recite at the tail. `FetchSpillTool{spill}` `{locator, offset?, limit?}`.
**Tests:** `read_defaults_to_100_line_window`; `read_rejects_relative_and_outside_paths`; `edit_requires_unique_match` (0 and 2 matches ⇒ errors); `edit_runs_json_syntax_check`; `write_creates_parents`; `search_summarizes_all_matches_respecting_gitignore`; `plan_render_lists_items_with_status`; `fetch_spill_pages_content`.

### Task 6: Native session loop (turn/step) with verify-before-done
**Files:** `barkcli-runtime/src/session.rs`, `tests/session.rs`.
**Interfaces:** `SessionConfig{session_id, cwd, model, effort, max_tokens, budget: BudgetLimits, verify_rounds: u32 (default 1), retry: RetryPolicy, system_prompt}`; `NativeSession::new(cfg, provider: Arc<dyn Provider>, writer: LogWriter, db_path, pipeline: ToolPipeline, plan: PlanState, price: Option<Price>)`; `async fn run_turn(&mut self, prompt: &str, scope: &CancelScope) -> Result<TurnOutcome{reason: TurnEndReason, steps: u32, usage: Usage}>`; `steer(text)` (delivered at next step boundary as user message).
Loop per step: `step/start` → `request/header` → rebuild history from log → append plan recitation to the request tail (not logged as history) → provider.complete with retry (`llm/retry` events) → `assistant/attempt` (full blocks) → for each tool_use: `pipeline.call` (logs call/result) → `step/end`; if no tool_use and stop EndTurn: if verify rounds remain, append `user/message` with the verify nudge and continue, else `turn/end{Completed}`. Budget ledger charged per attempt; exceeded ⇒ `turn/end{Budget}`; cancel ⇒ `turn/end{Aborted}`; provider error after retries ⇒ `turn/end{Error}`.
**Tests (mock provider via scripted responses, no HTTP):** `completes_simple_turn_with_one_verify_round` (expects exactly one nudge, events order); `executes_tool_calls_and_feeds_results_back` (write tool creates a file; second request contains the tool_result); `thinking_is_replayed_verbatim_on_next_request`; `retries_rate_limit_then_succeeds` (llm/retry event logged); `budget_exhaustion_ends_turn_with_budget_reason`; `cancellation_ends_turn_aborted`; `steer_is_delivered_at_next_step`; `crash_recovery_closers_then_continue` (recover_session then run_turn works).

### Task 7: `barkcli agent run` headless command + trajectory export
**Files:** `barkcli-runtime/src/cli.rs`, `barkcli-cli/src/main.rs`, `barkcli-cli/Cargo.toml`, `barkcli-cli/tests/cli.rs`.
**Interfaces:** `barkcli agent run [--headless] [--cwd DIR] [--model M] [--effort off|low|high|max] [--provider deepseek|anthropic] [--base-url URL] [--max-usd N] [--db PATH] "<task>"`; API key from `DEEPSEEK_API_KEY` / `ANTHROPIC_API_KEY` (config `provider.api_key_env` override); prints final assistant text and a JSON summary line `{"reason","steps","usage","cost_usd"}`; `barkcli agent export --db PATH --session ID` prints the session trajectory as JSON (messages + tool calls + usage). Defaults come from layered config (`model.name`, `model.effort`, `provider.base_url`).
**Tests:** `agent_run_against_mock_server_completes` (spawn mock SSE server, run binary with `--base-url`, assert exit 0, file created by a tool call, summary line); `agent_run_without_api_key_fails_clearly`.

### Task 8: Harbor adapter + docs + close M2
**Files:** `bench/barkcli_bench/barkcli_agent.py` (marked UNVERIFIED like dsh adapter), `bench/README.md`, `barkcli-runtime/README.md`, `README.md`, `AGENTS.md`, `docs/content/COMMANDS.md`, `tasks/harness-v1-roadmap.md`, claims (`landing-next/src/lib/claims.json` real-local-agent-chat gap text).
**Steps:** clippy -D warnings on runtime; panic audit; full workspace + web + site build; Mac app deploy (CLI changed); roadmap M2 ticks (dev-set score remains pending the paid run).
