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
barkcli agent export --session agent-1764750000000 > trajectory.json
```

Prints the final answer, then a JSON summary line: `{"session","reason","steps","usage","cost_usd","final_text"}`.
Exit code 0 only when the turn completed. Events are stored in `~/.local/share/barkcli/events.sqlite` (`--db` to change).

## Modules

| Module | Responsibility |
|---|---|
| `model` | Provider-neutral request/response types (Anthropic Messages shapes) |
| `provider::anthropic` | Streaming SSE client; `Dialect::{Anthropic, DeepSeek}` (DeepSeek effort encoding is **unverified**) |
| `history` | Rebuilds the model-visible conversation from the event log (thinking signatures preserved) |
| `sandbox` | macOS Seatbelt (deny-default) / Linux bwrap; `Enforcement::None` elsewhere |
| `tools` | `bash` (persistent, sandboxed, env allowlist), `read`, `write`, `edit`, `search`, `plan`, `fetch_spill` |
| `session` | Turn/step loop: retries, budget, cancellation, steering, verify-before-done |
| `cli` | `barkcli agent run` / `export` |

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
