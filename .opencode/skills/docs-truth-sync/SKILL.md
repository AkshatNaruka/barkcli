---
name: docs-truth-sync
description: Keeps barkcli's README, landing site (landing-next), llms-full.txt, comparisons and docs consistent with the code by generating facts instead of typing them. Use this skill whenever a task adds or changes a feature, command, MCP tool, provider, install method or claim, or when numbers (tool counts, provider lists, supported OS) appear in README.md, landing-next/src/lib/*.ts, docs/content/*.md or AGENTS.md.
---

# Docs truth sync

The site, README and llms-full.txt currently disagree (MCP tool count appears as 19, 56/76 and 101). Hand-typed facts drift, so generate them.

## Rules
1. **Numbers and lists come from code.** Use `barkcli-cli/src/bin/gen-docs.rs` to emit tool counts, command tables, provider capability matrix and supported platforms into `docs/generated/*.json` (and markdown snippets).
2. README and landing pages **import** generated data; no literal counts in prose. If you must write a number, write "see the generated table".
3. **Claims must be checkable.** Before writing "works with X", confirm the adapter is runnable (not `ProbeOnly`). Before writing "signed", confirm notarization. Before writing "no accounts", confirm no license gate exists.
4. CI step: run `gen-docs`, fail if `git diff --exit-code` shows changes.
5. Keep AGENTS.md short (under ~150 lines): commands, layout, invariants, never-do list. Long process manuals go to `docs/internal/`.

## Steps for a feature change
1. Implement and test the feature.
2. Run `cargo run -p barkcli-cli --bin gen-docs`.
3. Update prose that is not generated (why it matters, one example).
4. `npm --prefix landing-next run build` and `npm --prefix web test -- --run`.
5. Search for stale phrases: `rg -n "MCP tools|works with|codesigned|no accounts|100%"` and verify each hit.

## Positioning line (keep consistent)
"barkcli is the management layer for AI agents: intent in, plans out, isolated worktrees, tests as the gate, and a merge train for whatever passes." Do not describe it as a kanban board.
