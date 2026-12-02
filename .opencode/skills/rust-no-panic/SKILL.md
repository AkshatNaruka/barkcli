---
name: rust-no-panic
description: Procedure for removing unwrap/expect/panic from barkcli's long-running Rust code (server, runtime, agent loop, MCP) without changing behaviour. Use this skill whenever the user mentions unwrap, expect, panics, crashes of `barkcli serve`, clippy unwrap_used, error handling, anyhow/thiserror, or robustness of the server or runner.
---

# Rust: no panics in long-running paths

A panic in the server or runner drops every live run. The repo has roughly 700 `.unwrap()` calls outside obviously-test lines (some are inside `#[cfg(test)]`, so measure first).

## Steps
1. **Measure.** Add `#![warn(clippy::unwrap_used, clippy::expect_used)]` to `barkcli-server`, `barkcli-core/src/runtime`, `agent`, `mcp`. Run `cargo clippy --all-targets 2>&1 | grep -c unwrap_used` and record the baseline in the PR.
2. **Work by module, hottest first:** request handlers, run loop, provider streaming, gate, merge train.
3. **Pick the right replacement:**
   - fallible with context: `.context("what we were doing")?` (anyhow)
   - lock poisoning: `lock().unwrap_or_else(|e| e.into_inner())` when state is still valid
   - impossible by construction: `expect("invariant: <why>")` plus a comment; allow it locally with `#[allow(clippy::expect_used)]`
   - HTTP handlers: map errors to a typed `ApiError` with status codes, never a 500 panic
4. **Add a safety net:** install a panic hook that logs the backtrace and, at run boundaries, `catch_unwind` (or a task join error) that marks the run `Failed` with reason `Crashed` instead of killing the process.
5. **Test:** malformed JSON bodies, missing files, poisoned locks, and a deliberately panicking provider thread must each leave the server up.

## Rules
- One module per PR; behaviour-preserving; tests green after each.
- Do not silence a lint repo-wide to make a PR pass.
- Never replace `unwrap` with `unwrap_or_default` where a default hides a real error (for example an empty gate profile).

## Done when
`cargo clippy -p barkcli-server -p barkcli-core -- -D clippy::unwrap_used` passes for the targeted modules.
