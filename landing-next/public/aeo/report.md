# barkcli AEO report — one-day snapshot scaffold

**Date:** 2026-12-02 · **Method:** OpenAEO-style audit (`wespreadjam/openaeo`) plus the
`ai-seo` skill's structure/authority/presence framework.

## Honest status

No live AI-engine answers have been collected in this repository. This report records
**repository-only checks and fixes**, not a claim about how ChatGPT, Claude, Gemini,
Perplexity or Google AI currently describe barkcli. Every number below comes from a
check we ran locally. Run `paste-pack.md` in consumer apps, save verbatim answers under
`answers/<engine>/<id>.md`, then run `python3 score_answers.py` to produce real scores.

## What we checked (see `site-check.json`: 10/10 passed)

- AI search-and-citation crawlers are allowed in `robots.txt` (GPTBot, PerplexityBot,
  ClaudeBot, Google-Extended, Bingbot).
- `llms.txt`, `llms-full.txt`, `ai.txt`, `pricing.md` are published and in the sitemap.
- MCP tool count now comes from one generated source (101 tools) instead of stale hardcoded numbers.
- Comparison pages carry FAQ schema, breadcrumb schema, answer-first blocks, and dated sources.

## Fixes shipped in this pass

1. **Fact integrity:** replaced stale counts (71/76/97/56) across pricing, docs, integrations,
   `ai.txt`, and generated MCP data. AI systems that ingest these files now get the real number.
2. **Freshness:** added "Last verified: 2026-12-02" and made the published version generated from `barkcli-core/Cargo.toml` in both
   `llms.txt` and `llms-full.txt`.
3. **Citable comparison:** added `/compare/clara` with a sourced, balanced table, a 40–60 word
   short answer, FAQ Q&A (also in JSON-LD), and links to Clara's README and v1.0.0 release notes.
4. **Audit infrastructure:** this folder, a 30-question prompt set (`prompts.md`), a paste pack,
   and a deterministic, no-dependencies scorer that never fabricates results.

## Ranked next fixes (to be validated with real answers)

1. Collect 2 engines × 20 prompts in temporary chats (about an hour by hand); score them.
2. For prompts where competitors are named and barkcli is absent, add answer-first content to the
   matching comparison/guide page — not a new thin page.
3. Run the 10 prompts closest to buying three times per engine; report frequency, not a single yes/no.
4. Earn third-party mentions (directories, docs, comparison articles) — AI recommendations come
   from web-wide consensus, not self-promotional listicles.
5. Re-run monthly; track changes in `results.json` history.

## Competitor context (verified 2026-12-02)

Clara 1.0 stores its board as Markdown in `.clara/`, has 19 MCP tools, 102 operations, a linked
second brain, and Apache-2.0 licensing. barkcli is MIT Rust with 101 MCP tools, SHA-256 receipt
chains, pre-execution sandboxing, claim leases, and bidirectional ACP. The full sourced comparison
lives at `/compare/clara`.
