# Implementation Plan: SEO / AEO / GEO leadership for barkcli

## Overview

Make barkcli the most accurately described, extractable, and citable agent-management
project in AI answers. Research basis: Clara 1.0 (Apache-2.0, `.clara/` Markdown board,
19 MCP tools, 518 stars, second-brain wiki), Illyism/seo-skills (32 output-first SEO
skills), wespreadjam/openaeo (honest AEO audit with `aeo/` folder and scoring), and the
`ai-seo` skill (structure → authority → presence; facts over filler).

**Branch:** `seo/aeo-geo-leadership`. Do not overwrite `tasks/plan.md` or the v1.0 plans.

## Comparison verdict (research, 2026-12-02)

- **barkcli is stronger** in deterministic verification, merge coordination, multi-agent
  pools, protocol interoperability (ACP + MCP), and local-app surfaces.
- **Clara is stronger** in repo-native Markdown ticket files, second-brain wiki with
  backlinks, trust-on-first-use command approval, static board export, importers, and
  marketing clarity. These are ideas to adopt/document, not reasons to switch.
- Content must be honest: no invented statistics, sourced claims, dated 2026-12-02.

## Tasks

### 1. Fact integrity (highest AEO impact — AI repeats stale numbers)
- [x] Regenerate `MCP_TOOL_COUNT` from source with `npm run gen:mcp`
- [x] Fix stale tool counts in `pricing.md`, docs/autopilot, integrations FAQ, `ai.txt`, `llms.txt`, `llms-full.txt`
- [x] Refresh updated dates to 2026-12-02; add "Last verified" signals

### 2. Sourced comparison content (highest-citation format)
- [x] Add `clara` entry to `lib/comparisons.ts` with a dated, sourced feature table
- [x] Add answer-first definition/FAQ blocks to the dynamic compare page (schema + 40–60 word answers)
- [x] Add `/compare/clara` to compare index and sitemap automatically via data

### 3. Machine-readable surfaces
- [x] Extend `llms.txt` / `llms-full.txt` with the Clara comparison and corrected facts
- [x] Keep `robots.txt` allowing search-and-citation AI bots (already correct — verify only)
- [x] Add `public/aeo/` audit scaffold: brand.json, prompts.md, paste-pack.md, site-check.json, results.json, report.md, deterministic `score_answers.py`

### 4. Use the requested skills
- [x] Install relevant `Illyism/seo-skills` (on-page, ai-seo-report, content-coverage, vs-and-alternatives, unslop-seo) and `wespreadjam/openaeo` into `.agents/skills/`
- [x] Apply `on-page`/`unslop-seo` rules to the new comparison copy (answers first, no fluff)

### 5. Verification
- [x] `npm --prefix landing-next run build` static export clean
- [x] `cargo test --workspace` and web tests unchanged/green
- [x] No fabricated metrics in any published or audit file

## Risks
| Risk | Mitigation |
|------|------------|
| Stale numbers across many files | Single source of truth + regeneration script; grep for old counts |
| AI-answer collection needs human interaction | Ship an honest audit scaffold + paste pack; never fabricate answers |
| Static export breaks on new route | Build check before commit |
| Concurrent master version bumps | Rebase before final push; align crate versions if bumped |
