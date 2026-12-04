# Launch Wave 0 — Launch Blockers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** CI fully green on `master`, every merge publishes a GitHub Release that the website's one-line installer actually installs, and the three run-honesty bugs found in the recorded run are fixed.

**Architecture:** Workflow fixes are pinned by shell/python tests under `scripts/tests/` that run in CI's lint job; the real proof is a release published by CI plus an install smoke job that installs that exact release on Linux and macOS. Code fixes live in `barkcli-core` (`commands/run_cmd.rs`, `agent/decompose.rs`) and are pinned by the existing `tests/runner_loop.rs` harness (scripted agent, no models).

**Tech Stack:** GitHub Actions YAML, bash + python3 (`yaml` via PyYAML is not guaranteed — tests parse with `python3 -c` and plain text checks), Rust (barkcli-core).

**Spec:** `docs/superpowers/specs/2026-12-04-launch-readiness-design.md` §2, §3, §4 Wave 0.

## Global Constraints

- Success criteria (spec §2, items 3–5): every CI job green on `master` incl. `Test (ubuntu-latest)` and `macOS app bundle`; merging to `master` publishes a GitHub Release whose tag equals the version bump with CLI binaries (macOS arm64 + x86_64, Linux x86_64 + aarch64), `Bark.dmg`, `install.sh`, `install-app.sh`, `SHA256SUMS`; the site's `curl … install.sh | sh` installs that release on macOS and Linux and `barkcli --version` prints it.
- Out of scope (spec §7): Windows builds; code signing/notarization.
- GitHub fact (spec §3): `workflow_dispatch` events created with `GITHUB_TOKEN` always create workflow runs; tag pushes made with it do not.
- No paid model runs; every agent in tests is a script (`BARKCLI_AGENT_CMD`).

## Review Focus

1. A merge to `master` whose release build fails half-way must not publish a release missing the CLI tarballs the installer needs (the release job must depend on every CLI leg).
2. `install.sh` pinned to the new tag must verify the tarball against `SHA256SUMS` from the same release (a sums file missing the CLI entries would make every install fail).
3. A run where the agent changes nothing must not move the card to done or count a merge.
4. A web repo (React/Vite/Next) must still get a Frontend task; a Rust/Python/Node-library repo must not.
5. Auto-release on a docs-only merge still dispatches exactly one Release run (no duplicate from a tag push).

---

### Task 1: Retired runner images

**Files:**
- Modify: `.github/workflows/ci.yml` (job `macos-app`: `runs-on: macos-14`)
- Create: `scripts/tests/test_workflow_runners.sh`
- Modify: `.github/workflows/ci.yml` lint job (run the new test next to `test_release_crate_list.sh`)

- [ ] **Step 1: Write the failing test**

```bash
#!/usr/bin/env bash
# Retired GitHub runner images make jobs cancel instantly with zero steps
# (macos-13 retired; macos-14 cancelled every master run in 2026-12).
set -euo pipefail
cd "$(dirname "$0")/../.."
fail=0
for label in macos-13 macos-14 windows-2019 ubuntu-20.04; do
  if grep -n "runs-on: *${label}\b\|os: *${label}\b" .github/workflows/*.yml; then
    echo "retired runner label in workflows: ${label}"; fail=1
  fi
done
exit $fail
```

- [ ] **Step 2: Run it** — `bash scripts/tests/test_workflow_runners.sh` → Expected: FAIL listing `ci.yml … macos-14` and `release.yml … macos-14/macos-13`.
- [ ] **Step 3: Fix** — `ci.yml` `macos-app.runs-on: macos-latest`. (release.yml is fixed in Task 2; until then the test fails only on release.yml.)
- [ ] **Step 4: Wire into CI** — lint job step after the crate-list test: `run: bash scripts/tests/test_workflow_runners.sh`.
- [ ] **Step 5: Commit** — `git commit -m "ci: macOS app bundle job off the retired macos-14 image"`

### Task 2: Release workflow that publishes what the installers download

**Files:**
- Modify: `.github/workflows/release.yml`
- Create: `scripts/tests/test_release_workflow.py`
- Modify: `.github/workflows/ci.yml` lint job (run it)

**Interfaces:**
- Produces assets on every release: `barkcli-{x86_64,aarch64}-unknown-linux-gnu.tar.gz`, `barkcli-{x86_64,aarch64}-apple-darwin.tar.gz`, `Bark.dmg`, `Bark-macOS.tar.gz`, `install.sh`, `install-app.sh`, `SHA256SUMS` (covers every asset above). Consumed by Task 4.

- [ ] **Step 1: Write the failing test** (`scripts/tests/test_release_workflow.py`, stdlib only — line-based checks on the YAML text):

```python
#!/usr/bin/env python3
"""Pins the release workflow to the assets the website installers download."""
import pathlib, re, sys

wf = pathlib.Path(".github/workflows/release.yml").read_text()
errors = []

def need(cond, msg):
    if not cond:
        errors.append(msg)

need("x86_64-pc-windows-msvc" not in wf, "Windows CLI build must be removed (out of scope v1)")
need("build-windows-app:" not in wf, "Windows app job must be removed")
for target in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "x86_64-apple-darwin", "aarch64-apple-darwin"]:
    need(f"target: {target}" in wf, f"CLI build for {target} missing")
need("package-dmg.sh" in wf, "macOS app job must run desktop/scripts/package-dmg.sh")
for asset in ["Bark.dmg", "Bark-macOS.tar.gz", "install.sh", "install-app.sh", "SHA256SUMS"]:
    need(f"artifacts/{asset}" in wf, f"release must attach {asset}")
m = re.search(r"\n  checksums:\n(?:.*\n)*?    needs: \[([^\]]*)\]", wf)
need(m and {s.strip() for s in m.group(1).split(",")} >= {"build", "build-macos-app"}, "checksums must need build and build-macos-app")
m = re.search(r"\n  release:\n(?:.*\n)*?    needs: \[([^\]]*)\]", wf)
need(m and {s.strip() for s in m.group(1).split(",")} == {"build", "checksums", "build-macos-app"}, "release must need exactly build, checksums, build-macos-app")
need(re.search(r"build-linux-app:\n(?:.*\n)*?    continue-on-error: true", wf) is not None, "Linux desktop app must be non-blocking")

auto = pathlib.Path(".github/workflows/auto-release-on-merge.yml").read_text()
need("actions: write" in auto, "auto-release job needs actions: write to dispatch release.yml")
script = pathlib.Path("scripts/auto_release_on_master.sh").read_text()
need("gh workflow run release.yml" in script, "auto-release must dispatch release.yml (tag pushes by GITHUB_TOKEN start nothing)")

if errors:
    print("\n".join(errors)); sys.exit(1)
print("release workflow ok")
```

- [ ] **Step 2: Run it** — `python3 scripts/tests/test_release_workflow.py` → Expected: FAIL (Windows present, no package-dmg, needs mismatch, no dispatch).
- [ ] **Step 3: Edit `release.yml`:**
  - Remove the `windows-latest` matrix leg and the whole `build-windows-app` job.
  - `build-macos-app`: one leg `os: macos-latest, arch: arm64`; after `build-macos-app.sh` run `bash desktop/scripts/package-dmg.sh`; upload `desktop/target/release/bundle/dmg/Bark.dmg` and `Bark-macOS.tar.gz` (`if-no-files-found: error`) as artifact `Bark-macos-arm64`.
  - `build-linux-app`: add `continue-on-error: true`.
  - `checksums`: `needs: [build, build-macos-app]`; download `barkcli-*` and `Bark-macos-*`; `sha256sum *.tar.gz Bark.dmg > SHA256SUMS` (regenerated from the files, not concatenated `.sha256` files).
  - `release`: `needs: [build, checksums, build-macos-app]`; VSIX step `continue-on-error: true`; drop `install.ps1`, `*.exe`, `*.msi`; `files:` lists `artifacts/*.tar.gz`, `artifacts/Bark.dmg`, `artifacts/Bark-macOS.tar.gz`, `artifacts/install.sh`, `artifacts/install-app.sh`, `artifacts/SHA256SUMS`, `artifacts/*.vsix`; set `fail_on_unmatched_files: true` for the non-optional set by splitting the VSIX into a second upload step with `fail_on_unmatched_files: false`.
- [ ] **Step 4: Edit auto-release** — `auto-release-on-merge.yml` permissions add `actions: write`; step env `GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}`. In `scripts/auto_release_on_master.sh` after `git push origin "$NEXT_TAG"`:

```bash
  # Tag pushes made with GITHUB_TOKEN start no workflows; workflow_dispatch does.
  gh workflow run release.yml --ref "$NEXT_TAG" -f version="$NEXT_TAG"
  echo "==> Dispatched release.yml for $NEXT_TAG"
```

- [ ] **Step 5: Run tests** — `python3 scripts/tests/test_release_workflow.py` → `release workflow ok`; `bash scripts/tests/test_workflow_runners.sh` → exit 0; `python3 -c "import yaml"` is not required; validate YAML with `ruby -ryaml -e 'YAML.load_file(ARGV[0])' .github/workflows/release.yml` (ruby ships on macOS) → no error.
- [ ] **Step 6: Wire into CI lint job** — `run: python3 scripts/tests/test_release_workflow.py`.
- [ ] **Step 7: Commit** — `git commit -m "ci(release): publish the assets the installers download; dispatch on every master bump"`

### Task 3: Install smoke test against the published release

**Files:**
- Modify: `.github/workflows/release.yml` (new job `install-smoke`)
- Modify: `scripts/tests/test_release_workflow.py` (assert the job exists and needs `release`)

- [ ] **Step 1: Extend the test** — append to the checks:

```python
m = re.search(r"\n  install-smoke:\n(?:.*\n)*?    needs: \[?release\]?", wf)
need(m is not None, "install-smoke must run after release")
need("BARKCLI_VERSION" in wf and "barkcli --version" in wf, "install-smoke must install the pinned tag and check the version")
```

- [ ] **Step 2: Run it** → Expected FAIL "install-smoke must run after release".
- [ ] **Step 3: Add the job:**

```yaml
  install-smoke:
    name: Install from the published release (${{ matrix.os }})
    needs: release
    strategy:
      fail-fast: false
      matrix:
        os: [ubuntu-latest, macos-latest]
    runs-on: ${{ matrix.os }}
    steps:
      - name: Install with the website one-liner, pinned to this release
        env:
          TAG: ${{ inputs.version || github.ref_name }}
        run: |
          set -euo pipefail
          curl -fsSL "https://github.com/${{ github.repository }}/releases/download/${TAG}/install.sh" \
            | BARKCLI_VERSION="$TAG" BARKCLI_INSTALL_DIR="$HOME/.local/bin" sh
          "$HOME/.local/bin/barkcli" --version | tee version.txt
          grep -q "${TAG#v}" version.txt
```

- [ ] **Step 4: Run test** → `release workflow ok`.
- [ ] **Step 5: Commit** — `git commit -m "ci(release): install smoke test installs the published release on Linux and macOS"`

### Task 4: Receipts record the backend that actually ran

**Files:**
- Modify: `barkcli-core/src/commands/run_cmd.rs` (receipt builder call ~L2104; backend label ~L572/L1112)
- Test: `barkcli-core/tests/runner_loop.rs`

**Interfaces:**
- Produces: `fn provider_label(injected: bool, backend: Option<&SessionBackend>) -> String` in `run_cmd.rs` — `"agent-cmd"` when `BARKCLI_AGENT_CMD` is set, else the backend's `as_str()`, else `"human"`.

- [ ] **Step 1: Write the failing test** — in `run_loop_success_then_failure_paths`, after the success report:

```rust
    let receipts = std::fs::read_dir(root.join(".board/receipts")).unwrap()
        .filter_map(|e| e.ok()).map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json")).collect::<Vec<_>>();
    assert!(!receipts.is_empty(), "a merged task writes a receipt");
    for p in receipts {
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(v["agent"]["provider"], "agent-cmd", "receipt names the backend that ran: {}", p.display());
    }
```

- [ ] **Step 2: Run** — `cargo test -p barkcli-core --test runner_loop run_loop_success_then_failure_paths` → Expected FAIL (`"opencode"`/detected backend ≠ `"agent-cmd"`) on a machine with a detected backend; if none is detected it reports `"human"`, also ≠.
- [ ] **Step 3: Implement** — add `provider_label`, thread it into the receipt function (replace `session.backend.as_str()` with the label), and reuse it at the two existing `"agent-cmd"` call sites.
- [ ] **Step 4: Run** → PASS; `cargo test -p barkcli-core --test runner_loop` all pass.
- [ ] **Step 5: Commit** — `git commit -m "fix(run): receipts name the backend that actually ran"`

### Task 5: A task with no changes is reported, not merged

**Files:**
- Modify: `barkcli-core/src/commands/run_cmd.rs` (candidate check ~L1385 `candidates_ok`; outcome statuses; `print_report` ~L2569)
- Test: `barkcli-core/tests/runner_loop.rs` (new test)

**Interfaces:**
- Produces: `TaskOutcome.status == "no-changes"` (merged = false); `RunReport` gains `no_changes: u32`; report line `"N completed · N failed · N no changes"`.

- [ ] **Step 1: Write the failing test:**

```rust
/// Review (launch Wave 0): an agent that changes nothing must not count as a merge.
#[test]
fn run_loop_no_changes_is_reported_not_merged() {
    let _serial = SERIAL.lock().unwrap();
    let root = unique_root("noop", 9);
    seed_repo(&root, "#!/bin/sh\necho 'looked around, changed nothing'\nexit 0\n");
    std::env::set_current_dir(&root).unwrap();
    write_board("run-board", &Board::new("run-board")).unwrap();
    std::env::set_var("BARKCLI_AGENT_CMD", "./fake-agent.sh");
    let report = run(RunOptions {
        intent: "Tidy the readme".into(),
        board: Some("run-board".into()),
        offline: true, yes: true,
        test_cmd: Some("node test.js".into()),
        max_attempts: 1, max_minutes: 2, idle_minutes: 1,
        ..Default::default()
    }).unwrap();
    std::env::remove_var("BARKCLI_AGENT_CMD");
    assert_eq!(report.completed, 0, "{:?}", report.tasks.iter().map(|t| &t.status).collect::<Vec<_>>());
    assert!(report.no_changes >= 1);
    assert!(report.tasks.iter().all(|t| !t.merged && t.status == "no-changes"));
    assert!(report.merged_branches.as_ref().map_or(true, |m| m.is_empty()));
}
```

- [ ] **Step 2: Run** → Expected FAIL (`no_changes` field missing → compile error; after adding the field, `completed` is ≥1).
- [ ] **Step 3: Implement** — when `gate.ok && agent_ok && !changes`: release the worktree, record outcome `status: "no-changes"`, `merged: false`, print `· <title> — no changes`; count in `RunReport.no_changes`; `print_report` shows the count; the card is not moved to done. Statuses mapping for runtime records: `"no-changes" => RunStatus::NotVerified`.
- [ ] **Step 4: Run** → PASS; whole `runner_loop` suite passes.
- [ ] **Step 5: Commit** — `git commit -m "fix(run): an agent that changes nothing is reported as no changes, never merged"`

### Task 6: Offline planning adds a Frontend task only for web repos

**Files:**
- Modify: `barkcli-core/src/agent/decompose.rs` (`CardDecompositionContext`, `decompose_as_tech_lead`)
- Modify: `barkcli-core/src/commands/run_cmd.rs` (~L470: build the context)
- Test: unit tests in `decompose.rs`

**Interfaces:**
- Produces: `CardDecompositionContext.has_web_sources: bool` (default false); `pub fn repo_has_web_sources(root: &Path) -> bool` in `decompose.rs`.

- [ ] **Step 1: Write failing tests:**

```rust
    #[test]
    fn tech_lead_skips_frontend_without_web_sources() {
        let card = test_card();
        let ctx = CardDecompositionContext { has_web_sources: false, ..Default::default() };
        let plan = decompose_task(&card, &AgentRole::TechLead, Some(&ctx));
        assert!(!plan.child_cards.iter().any(|c| c.title.ends_with("- Frontend")));
        let tests = plan.child_cards.iter().find(|c| c.title.ends_with("- Tests")).unwrap();
        assert!(tests.dependencies.iter().all(|d| !d.ends_with("- Frontend")));
    }

    #[test]
    fn tech_lead_keeps_frontend_for_web_repos() {
        let card = test_card();
        let ctx = CardDecompositionContext { has_web_sources: true, ..Default::default() };
        let plan = decompose_task(&card, &AgentRole::TechLead, Some(&ctx));
        assert!(plan.child_cards.iter().any(|c| c.title.ends_with("- Frontend")));
    }

    #[test]
    fn web_source_detection() {
        let dir = std::env::temp_dir().join(format!("bark-web-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname='x'").unwrap();
        assert!(!repo_has_web_sources(&dir));
        std::fs::write(dir.join("package.json"), r#"{"dependencies":{"react":"19"}}"#).unwrap();
        assert!(repo_has_web_sources(&dir));
        std::fs::remove_file(dir.join("package.json")).unwrap();
        std::fs::write(dir.join("src/App.tsx"), "export {}").unwrap();
        assert!(repo_has_web_sources(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }
```

- [ ] **Step 2: Run** — `cargo test -p barkcli-core --lib decompose` → Expected FAIL (field/function missing).
- [ ] **Step 3: Implement** — `repo_has_web_sources`: true if `package.json` dependencies/devDependencies contain any of `react`, `vue`, `svelte`, `next`, `vite`, `@angular/core`, `solid-js`; or a file with extension `tsx|jsx|vue|svelte` exists within depth 3 (skip `node_modules`, `target`, `.git`, `.board`, `dist`). `decompose_as_tech_lead` pushes Frontend only when `context.is_some_and(|c| c.has_web_sources)`; Tests depends on Backend (+ Frontend when present). `run_cmd` builds `CardDecompositionContext { has_web_sources: repo_has_web_sources(&root), ..Default::default() }`. Update `test_tech_lead_decomposition` to pass `has_web_sources: true` (its comment names Frontend).
- [ ] **Step 4: Run** → PASS; `cargo test -p barkcli-core --test runner_loop` still passes (Node-library seed repo → 3 tasks, ≥2 still complete).
- [ ] **Step 5: Commit** — `git commit -m "fix(plan): offline planning adds a Frontend task only when the repo has web sources"`

### Task 7: Ship and prove it

- [ ] **Step 1:** Full verification — `cargo test --workspace`, `cargo clippy -p barkcli-runtime -p barkcli-kernel --all-targets -- -D warnings`, `npm --prefix web test -- --run`, `npm --prefix landing-next run build`, `(cd bench && python3 -m pytest -q)`, all `scripts/tests/*` → all pass.
- [ ] **Step 2:** Push `feat/launch-readiness`; PR CI (runs on PRs to master) green.
- [ ] **Step 3:** Merge the PR to `master` (user-approved flow). Observe: CI green (all jobs), Auto Release bumps + dispatches Release, Release publishes the assets of Task 2, `install-smoke` green on both OSes.
- [ ] **Step 4:** Locally on macOS: `curl -fsSL https://github.com/AkshatNaruka/barkcli/releases/latest/download/install.sh | sh` → `barkcli --version` equals the new tag; `curl … install-app.sh | bash` installs Bark.app. Record in the ledger.
- [ ] **Step 5:** Update `claims.json` `continuous-releases` gap text to what remains for Wave 1 copy (status flips in Wave 3), roadmap, ledger; commit.
