# Design: Lightweight release profile for barkcli (v0.4.85+)

**Date:** 2026-12-09 · **Status:** approved for spec, pending user review
**Goal:** CLI release binary **< 15 MiB** (15,728,640 bytes), with **all features compiled in** and **no runtime behavior trade-offs**.

## 1. Why

barkcli was built in Rust specifically to be lighter than Node/Python agent harnesses. Measured on this checkout:

- `target/release/barkcli` — **33 MB** (unstripped; `__text` 19 MB)
- stripped copy — **25 MB**; gzip — **11 MB**
- macOS app bundle — **45 MB** (39 MB binaries + 6 MB web assets)
- daemon RSS — ~63 MB
- 356 crates in the default feature graph vs 249 without defaults
- 116,060 lines of Rust across 12 workspace crates

Market comparison fetched 2026-12-09: Claude Code ~162 MB npm / ~238 MB native, Codex CLI ~400+ MB unpacked, Aider requires a Python environment. barkcli is already smaller but not yet at the "lightest" tier.

The main drivers are not source size but compiler output: unoptimized release defaults, full symbol/debug tables embedded in the binary, and unstripped dependent crates. No feature needs to be removed to hit the target.

## 2. Decisions (approved)

1. **One binary contains everything.** Default features stay `["tui", "serve", "eval", "verify", "sandbox", "protocol", "claims", "graph"]` (plus core/kernel/runtime). No feature removal, no separate `barkcli-full` artifact.
2. **No runtime trade-offs in barkcli's own code.** Keep `panic = "unwind"` (unwinding is part of current behavior); keep `opt-level = "s"` (balanced speed/size) for every workspace crate; keep typed `anyhow`/`thiserror` errors. Dependencies are size-tuned separately (below) because they are parsing, TLS and serde code, not harness hot paths.
3. **Externalize debug info.** `strip = "symbols"` + `debug = 1` + `split-debuginfo = "packed"` on macOS/Windows yields a small binary with a separate dSYM/PDB for symbolicated backtraces. On Linux, where `packed` is not universally supported, the release script will use `split-debuginfo = "off"` while keeping the same optimization settings; the Linux binary remains under the gate.
4. **Profile settings (verified):**
   ```toml
   [profile.release]
   opt-level = "s"
   lto = "fat"
   codegen-units = 1
   panic = "unwind"
   strip = "symbols"
   debug = 1
   split-debuginfo = "packed"

   [profile.release.package."*"]
   opt-level = "z"
   ```
   Measured on macOS arm64: **14,899,184 bytes = 14.21 MiB**, MCP smoke OK (101 tools, health board=dev). The original all-`s` profile landed at 15,757,136 bytes (15.03 MiB) and failed the gate once the provider-auth and usage work landed; a global `"z"` build was 11.8 MB but also size-tunes barkcli's hot paths. Dependency-only `"z"` keeps `"s"` where speed matters and still recovers ~0.8 MiB of headroom under the 15 MiB budget.
5. **Gate:** fail if `target/release/barkcli` exceeds **15 MiB**, checked by a script and CI. Gzip size is reported but not gated.
6. **No dependency pruning in this change.** `tokio`, HTTP stacks, and SQLite are untouched; that is a separate, riskier future spike.
7. **Fix the existing modularity bug:** gate the `acp` demo arm at `barkcli-cli/src/main.rs:890` with `#[cfg(feature = "protocol")]` so `--no-default-features` compiles. This does not change the default binary.

## 3. Scope

**In scope**
- Root `Cargo.toml`: add the verified `[profile.release]`.
- `desktop/Cargo.toml`: mirror the profile for the Tauri shell.
- `scripts/check_binary_size.sh`: build release, measure raw/gzip, enforce 15 MiB, run `scripts/mcp_smoke.py` on that binary.
- `.github/workflows/ci.yml`: add the size-gate step after tests.
- Release packaging: include the generated dSYM/PDB as an optional debug artifact (macOS/Windows); Linux ships the plain binary.
- `barkcli-cli/src/main.rs`: one `#[cfg]` fix.
- Docs: `AGENTS.md` (size budget + profile rationale), `README.md` (binary size / install footprint section), `docs/content/` release notes if needed. Document `cargo clean` for the ~9.6 GB local `target/release/deps` cache (build artifact, not shipped).

**Out of scope**
- Feature removal, dependency pruning, RAM optimization, web asset reduction, Tauri bundle restructuring.

## 4. Data flow / verification

1. `cargo build --release -p barkcli` — produces binary + external debug artifact.
2. `scripts/check_binary_size.sh` — reads byte size, compares to 15 MiB, prints gzip size, calls MCP smoke.
3. CI runs the same script; local agents run `npm run app:verify` for the full app refresh.
4. `cargo test --workspace`, web tests, and `npm run app:verify` remain the behavioral gates; dev/test profiles unchanged.

## 5. Error handling / risks

- **Linux `packed` support:** script overrides `CARGO_PROFILE_RELEASE_SPLIT_DEBUGINFO=off` on Linux; if Cargo rejects the profile field at manifest parse time, use a `[profile.release]` without `split-debuginfo` plus explicit `RUSTFLAGS="-C split-debuginfo=packed"` only in the macOS release job. Verify in CI.
- **Release build time:** ~3 min with fat LTO; acceptable, dev/test unaffected.
- **Backtraces:** symbol names come from the external dSYM/PDB; the shipped binary contains no symbol table. Typed error messages remain in the binary.
- **Size drift:** dependency additions can push past 15 MiB; the CI gate is the ratchet.

## 6. Acceptance criteria

- `cargo test --workspace` and web tests pass.
- `cargo build --release -p barkcli` yields a binary ≤ 15 MiB with all default features.
- `scripts/check_binary_size.sh` passes locally and in CI.
- `scripts/mcp_smoke.py` reports 101 tools and health OK against the release binary.
- `cargo build --release -p barkcli --no-default-features` succeeds.
- `npm run app:verify` passes; app bundle is expected to drop from ~45 MB to ~21–25 MB.

## 7. Self-review

- No placeholders/TODOs; measurements and exact byte counts included.
- Architecture matches decisions: one binary, no pruning, external debug info.
- Scope is one focused release-profile change with a size gate.
- Ambiguity resolved: "15 MB" interpreted as 15 MiB (macOS convention) with exact byte threshold; Linux handling explicit.
