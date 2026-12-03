# barkcli-runtime

barkcli's native coding agent, built on [`barkcli-kernel`](../barkcli-kernel). Design:
[spec §4](../docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md#4-native-runtime-providers-tools) ·
plan: [M2](../docs/superpowers/plans/2026-12-03-m2-native-runtime.md).

## Use

```bash
export DEEPSEEK_API_KEY=...
barkcli agent run "make the failing test in tests/parser.rs pass"
barkcli agent run --model deepseek-v4-flash --effort max --max-usd 2 --cwd ./repo "<task>"
barkcli agent run --provider anthropic --model claude-sonnet-5-5 "<task>"   # ANTHROPIC_API_KEY
barkcli agent run --provider openrouter --model <slug> "<task>"           # OPENROUTER_API_KEY
barkcli agent run --provider ollama --model qwen3-coder "<task>"          # local, no key
barkcli agent run --continue agent-1764750000000 "now add tests"         # new turn, same session
barkcli agent run --handoff agent-1764750000000 "finish the migration"   # fresh session seeded from a summary
barkcli agent export --session agent-1764750000000 > trajectory.json
```

Prints the final answer, then a JSON summary line: `{"session","reason","steps","usage","cost_usd","cache_hit_rate","final_text"}`.
Exit code 0 only when the turn completed. Events are stored in `~/.local/share/barkcli/events.sqlite` (`--db` to change).

## Modules

| Module | Responsibility |
|---|---|
| `model` | Provider-neutral request/response types (Anthropic Messages shapes) |
| `provider::anthropic` | Messages API streaming; `Dialect::{Anthropic, DeepSeek}` (DeepSeek effort encoding is **unverified**); Anthropic cache breakpoints |
| `provider::openai` | Chat Completions streaming for OpenAI / OpenRouter / Ollama / DeepSeek chat; `reasoning_content` passback |
| `context` | Pressure ladder: token estimate, step-boundary cuts, epoch spacing, summary prompt |
| `history` | Rebuilds the model-visible conversation from the event log (thinking signatures preserved) |
| `sandbox` | macOS Seatbelt (deny-default) / Linux bwrap; `Enforcement::None` elsewhere |
| `tools` | `bash` (persistent, sandboxed, env allowlist), `read`, `write`, `edit`, `search`, `plan`, `fetch_spill` |
| `session` | Turn/step loop: retries, budget, cancellation, steering, verify-before-done |
| `memory` | Core memory store + `memory` / `memory_search` tools, write rules, taint |
| `acp` | ACP stdio server |
| `cli` | `barkcli agent run` / `export` |

## Context management

Requests are **append-only** between context epochs, so provider prefix caches keep hitting. When the estimated context
passes `context.mask_trigger_tokens` (default 60k), old tool outputs become placeholders in one logged `context/mask`
epoch (the last `context.keep_recent_steps`, default 10, stay verbatim). If it is still above
`context.compact_trigger_tokens` (default 120k), one tool-less call writes a summary that replaces whole old steps
(`compaction/summary`, original task kept, spend charged to the budget). Epochs are spaced by
`context.min_steps_between_epochs` (default 5). Long multi-session work: `--handoff` starts a fresh thread from a summary.
Summaries are presented to the model as delimited untrusted data.

## Memory

- **Core memory** (`memory` tool): ≤6,000 chars per project, folded from `memory/delta` events (add / patch / retire —
  never rewritten), each entry with provenance (session, git HEAD) and path anchors. A frozen snapshot is loaded into the
  system prompt at session start as delimited untrusted data; entries whose anchors vanished are skipped as stale. The run
  summary lists `memory_ids` and `stale_memory_ids`. `.barkcli/memory.md` is a generated, reviewable projection.
- **Write rules**: injection / exfiltration / credential / encoded-payload text rejected (zero-width characters stripped
  first); `lesson` entries need the id of a successful tool call as evidence; sessions with network access or without
  the sandbox are *tainted* and cannot write memory (taint carries over `--continue` and `--handoff`).
- **Episodic search** (`memory_search` tool): SQLite FTS5 over this project's past sessions — only sessions that started
  offline and were never tainted; the current session is excluded.

## ACP

`barkcli acp` speaks ACP over stdio and drives the native agent, one barkcli session per ACP session.

## Safety defaults

- OS sandbox on by default: writes only inside the workspace, temp dir and `--writable` dirs; no network unless `--network`;
  no Apple Events/launchd/keychain on macOS; host socket dirs hidden on Linux. `--no-sandbox` is explicit (use when a
  container is already the sandbox).
- The shell never inherits secrets (environment allowlist), has no controlling terminal, and is killed as a process group
  on timeout, cancellation or a dropped call.
- `write`/`edit` refuse paths outside the workspace, including via symlinks.

## Status

Tested against a local mock of the Messages API (no live calls in tests). Not yet measured on a benchmark — the dev-set
baseline run is pending approval (see `tasks/harness-v1-roadmap.md`).
