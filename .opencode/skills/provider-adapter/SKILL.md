---
name: provider-adapter
description: How to add, fix or test an agent provider adapter in barkcli (Claude Code, Codex, OpenCode, Cursor, Gemini/Antigravity, Grok, Kimi, ACP). Use this skill whenever the task mentions a provider, adapter, ProviderAdapter, RuntimeEvent, capabilities, stream-json parsing, model lists, session resume, or making a "detected" provider runnable.
---

# Provider adapter

Adapters turn a vendor CLI into normalized `RuntimeEvent`s. Code is in `barkcli-core/src/runtime/` (`provider.rs` trait, `providers.rs` implementations, `event.rs` events).

## Contract
Implement `ProviderAdapter` (`id`, `name`, `command`, `probe`, `capabilities`, `start`, `models`) and `RunHandle` (`send`, `steer`, `interrupt`, `wait`).
- **Capabilities are truth.** Set a flag only if it works end to end. The UI hides controls for false flags. If `steer` is false, `steer()` returns `Err(Unsupported)`, never `Ok(())`.
- **Normalize, don't leak.** Map vendor output to `Started`, `Message`, `ToolCall`, `ToolResult`, `Diff`, `PermissionRequest`, `Usage`, `Completed`, `Failed`, `Interrupted`, `TimedOut`.
- **Permission modes** map explicitly: `plan` (read-only), `manual`/`supervised` (ask), `auto`/`full` (bypass, sandbox required). Document each provider's mapping in a table in the module docs.
- **Session ids** must be captured from the stream and returned in `RunOutcome`; `None` breaks resume.
- **Spawning** goes through the shared exec module (process group, deadline, env allowlist, stdin prompt).

## Adding a provider (checklist)
1. Find its headless/structured mode (JSON stream, ACP, or print mode). If it only has a TUI, it is not runnable; keep it `ProbeOnly` and label it "detected, not runnable yet".
2. Record real sessions to `tests/fixtures/providers/<id>/*.jsonl` (simple task, tool use, failure, interrupt, resume).
3. Write the parser against fixtures; add contract tests: fixture in, expected `RuntimeEvent` list out.
4. Add to `ProviderRegistry::standard()`; fill capabilities honestly.
5. Add to the capability matrix in `docs/content/` (generated, see docs-truth-sync).
6. Add a scheduled CI job that runs a tiny real task against the live CLI (weekly) to catch upstream format drift.

## Done when
- Fixture tests pass offline.
- Interrupt kills the whole process group.
- The UI shows exactly the controls the capabilities allow.
