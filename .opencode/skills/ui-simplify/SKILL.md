---
name: ui-simplify
description: Design rules and checks for keeping barkcli's web/desktop UI simple, calm and Claude-like. Use this skill whenever a task touches web/src (surfaces, rail, composer, run card, review, settings, inbox, command palette), adds or moves a feature into the UI, or mentions clutter, simplicity, onboarding, design tokens, accessibility or screenshots.
---

# UI simplify

barkcli competes on trust, not on number of screens. The UI should show one input, one queue and one decision.

## Budget
- Default rail: **Build, Review, Projects**. Everything else sits under one "Tools" popover and the command palette (⌘K).
- Home screen: at most **7 interactive controls**.
- Each new feature must replace or hide something, or live behind ⌘K. If you cannot say what it removes, it does not ship on the main screen.

## Components
- **Composer:** provider + model, mode (Ask / Plan / Build), worktree toggle (on). Render only controls supported by `capabilities()`.
- **Inbox:** three states, Needs you / Working / Done. Working runs collapse to one line.
- **Run card:** plan summary, progress lines, verification badge (V0-V3), diff summary, `Merge` and `Send back`. Details expand inline, no inner tabs.
- **Honest badges:** show "not verified", "unsandboxed", "provider not runnable yet" instead of hiding limits.

## Visual rules
Neutral palette plus one accent, light and dark themes, flat surfaces (no glass, no 3D on default screens), one UI font and one mono, 14-15 px base, motion only to show state change. Empty states teach with one example and one sentence.

## Engineering rules
- Components under ~400 lines; split by feature.
- Types for API data come from the generated Rust types, never hand-written.
- Demo/fixture data (`lib/demo.ts`) must be code-split out of the production bundle.
- Keyboard first: ⌘K, ⌘N new run, ⌘⏎ send, J/K move through the inbox.

## Checks before finishing
1. `npm --prefix web test -- --run` and typecheck pass.
2. Playwright: fresh install -> pick repo -> run -> review -> merge, under 90 s on the demo repo; screenshot the home screen and assert the control count.
3. Axe/keyboard pass on dialogs and the review card.
4. Update the surface list in docs via docs-truth-sync, not by hand.
