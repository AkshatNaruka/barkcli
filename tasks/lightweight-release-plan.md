# Plan: Lightweight release profile (spec 2026-12-09)

- [x] Add verified `[profile.release]` to root and desktop Cargo.toml
- [x] Gate protocol-only `acp` arm in `barkcli-cli/src/main.rs`
- [x] Add `scripts/check_binary_size.sh` (15 MiB gate + gzip + MCP smoke; Linux `split-debuginfo=off`)
- [x] Add CI size-gate step after tests
- [x] Update release workflow: Linux debuginfo override; macOS dSYM artifact
- [x] Document size budget in AGENTS.md / README.md
- [x] Verify: workspace tests, web tests, release build size, no-default build, app refresh
