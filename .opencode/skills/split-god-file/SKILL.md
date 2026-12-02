---
name: split-god-file
description: Behaviour-preserving protocol for splitting oversized files in barkcli (barkcli-server/src/lib.rs at ~11k lines, core/src/mcp.rs, run_cmd.rs, runtime/providers.rs, and large React components like SettingsView or ThreadPane). Use this skill whenever a task says split, break up, modularize, refactor a big file, or reorganize routes or components, or when a file exceeds ~800 lines.
---

# Split a god file

The goal is smaller files and the same behaviour. Mixing a refactor with a behaviour change makes bugs impossible to bisect, so do only moves.

## Protocol
1. **Freeze behaviour.** Run the full test suite and note the pass count. If an area has no tests (for example server routes), write characterization tests first: call each route and snapshot the response shape.
2. **Plan the target layout** in the PR description (see the plan: `routes/{boards,cards,runs,threads,agents,memory,skills,settings,context,receipts,ws}.rs`, `state.rs`, `auth.rs`, `error.rs`).
3. **Move in slices**, one domain per commit: create the new module, move the functions and their types, fix imports, nothing else. Keep names and signatures identical.
4. **Verify each commit:** `cargo build`, `cargo test`, and `git diff --color-moved=dimmed-zebra --stat` shows lines moved, not rewritten.
5. **Only after all moves** consider cleanups (rename, dedupe) as separate commits.
6. **Frontend components:** extract subcomponents and hooks into sibling files, keep props identical, run `npm --prefix web test -- --run` and the Playwright flows.

## Rules
- Do not change public API paths, JSON shapes, CLI flags or events.
- Do not reformat unrelated code.
- Target under ~800 lines per Rust file and ~400 per React component.
- If a move needs a behaviour change, stop and open a separate task.

## Done when
The old file is a thin `mod`/router that wires modules together, tests are unchanged and green, and the diff is mostly "moved" lines.
