# M0 — Honesty + Baseline Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make every barkcli surface say only what is true (no fake tools, no silent no-op steering, no echo agent, no dead code, every website claim tied to code + tests), and stand up the benchmark infrastructure that measures Claude Code + DeepSeek and dsh + DeepSeek on the dev set.

**Architecture:** Small, independent honesty fixes in `barkcli-core`, `barkcli-protocol`, `barkcli-server`; a claims manifest (`landing-next/src/lib/claims.json`) enforced by a Node checker that runs before every site build; a Python `bench/` package around the Harbor framework with a tested results summarizer.

**Tech Stack:** Rust 2021 (anyhow, serde_json), Next.js 16 static export, Node ≥ 20 (`node:test`), Python ≥ 3.10 (Harbor, pytest).

**Spec:** `docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md` (§2, §6.3 step 4, §8 Claims CI, §9, §11 M0). Evidence: `docs/research/2026-12-03-harness-evidence.md`.

## Global Constraints

- Positioning: barkcli is "the management layer for AI agents" — never call it a kanban/board/project tool in code comments, copy, or commits (AGENTS.md).
- Never touch `barkcli-ios/` (AGENTS.md).
- No new `unwrap()`/`expect()`/`panic!` on input paths (skill `rust-no-panic`).
- Every task keeps `cargo test --workspace` green (baseline: 768 passed, 0 failed).
- Any change under `web/`, `desktop/`, `barkcli-server/`, `barkcli-cli/`, `barkcli-core/` must end with the Mac app updated: `bash scripts/deploy_mac_app.sh` (or `npm run app:update`) once committed (AGENTS.md); use `BARK_NO_AUTO_UPDATE=1` only for intermediate commits within a task series and run the deploy at the end of the plan.
- Website changes must pass `npm --prefix landing-next run build`; web changes must pass `npm --prefix web test -- --run` (CLAUDE.md).
- Benchmark dev set = Terminal-Bench **2.x/3.0 only**. Never run or tune on `terminal-bench@4.1.0` or `terminal-bench-cpu@4.1.0` (the CPU set overlaps 4.1 tasks) — 4.1 is touched exactly once in M5.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## Skills to use

| When | Skill |
|---|---|
| Before starting | `superpowers:using-git-worktrees` (branch `feat/m0-honesty-baseline`) |
| Every code task | `superpowers:test-driven-development`, `rust-no-panic` |
| Tasks 1–3 | `provider-adapter` (honest capability flags) |
| Task 5–6 | `docs-truth-sync` |
| Task 7 | `harness-bench` |
| Before each "done" claim | `superpowers:verification-before-completion` |
| End of plan | `code-review` (medium), `superpowers:finishing-a-development-branch` |

## Review Focus

1. **A client calls a planned agent-loop tool** (MCP `agent_loop_tools`, `/api/agent-loop/tools`, `barkcli agent-loop tools`) — it must see each tool marked `planned`, and calling one must return an error naming the milestone, never a fake success. → tests in Task 1.
2. **A user steers a running external agent** via `/api/sessions/{id}/steer` — the response must say `delivered: false` with a reason; the guidance is still recorded in the thread. → test in Task 2.
3. **An editor connects to `barkcli acp` and sends `session/prompt`** — it must get a JSON-RPC error (`-32000`) explaining the native runtime is not available yet, not its own text echoed back. → test in Task 3.
4. **A feature claim points at a renamed/deleted file or test** — the site build must fail with the offending slug and path. → tests in Task 5.
5. **The benchmark summarizer receives a trial that errored or timed out** — it must count as 0 (Terminal-Bench rule), not be dropped from the denominator. → test in Task 7.

---

### Task 1: Agent-loop tools report themselves as planned; approvals deny by default

**Files:**
- Modify: `barkcli-core/src/agent/agent_loop.rs` (ToolDef ~L48-76, `default_registry` L101-145, `call_tool` L362-370, tests L417-471)
- Modify: `barkcli-core/src/commands/agent_loop_cmd.rs:67-75` (`tools()`)
- Modify: `barkcli-core/src/mcp.rs:3689-3692` (`tool_agent_loop_tools`)
- Modify: `barkcli-server/src/lib.rs:1752-1755` (`agent_loop_tools_handler`)

**Interfaces:**
- Produces: `pub enum ToolStatus { Implemented, Planned { milestone: &'static str } }`; `ToolDef.status: ToolStatus`; `ToolDef::planned(name, description, requires_approval, milestone) -> ToolDef`; `ToolRegistry::describe() -> serde_json::Value` returning `[{"name","description","requires_approval","status","milestone"}]` sorted by name.

- [ ] **Step 1: Write the failing tests** — append inside `mod tests` in `agent_loop.rs`:

```rust
    #[test]
    fn builtin_tools_are_marked_planned_not_fake() {
        let r = default_registry();
        for name in r.list() {
            let tool = r.get(&name).expect("listed tool exists");
            assert!(
                matches!(tool.status, ToolStatus::Planned { milestone: "M2" }),
                "{name} must be marked planned until the native runtime ships"
            );
        }
    }

    #[test]
    fn planned_tool_errors_instead_of_faking_success() {
        let r = default_registry();
        let tool = r.get("read_file").expect("read_file registered");
        let err = (tool.handler)(&serde_json::json!({"path": "Cargo.toml"})).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("not implemented"), "got: {msg}");
        assert!(msg.contains("M2"), "got: {msg}");
    }

    #[test]
    fn describe_reports_status_and_milestone() {
        let v = default_registry().describe();
        let bash = v.as_array().unwrap().iter().find(|t| t["name"] == "bash").unwrap();
        assert_eq!(bash["status"], "planned");
        assert_eq!(bash["milestone"], "M2");
        assert_eq!(bash["requires_approval"], true);
    }

    #[test]
    fn approval_required_tool_is_denied_without_approver() {
        let mut registry = ToolRegistry::default();
        registry.register(ToolDef::new("danger", "needs approval", true, |_| {
            Ok(serde_json::json!({"ran": true}))
        }));
        let provider = Arc::new(FakeProvider::new());
        let agent_loop = AgentLoop::new("card-approval", provider).with_registry(registry);
        let err = agent_loop.call_tool("danger", serde_json::json!({})).unwrap_err();
        assert!(err.to_string().contains("approval required"), "got: {err}");
    }
```

Also replace the body of the existing `registry_lists_builtins` test — keep it as is (it still passes).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test -p barkcli-core --lib agent::agent_loop`
Expected: compile errors `cannot find type ToolStatus`, `no method named describe`.

- [ ] **Step 3: Implement** — in `agent_loop.rs`:

Add after the `InboxMessage` impl:

```rust
/// Whether a registered tool actually does its job today.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Implemented,
    /// Declared so clients can see the planned surface; calling it errors.
    Planned { milestone: &'static str },
}
```

Add the field to `ToolDef` (`pub status: ToolStatus,`), set `status: ToolStatus::Implemented` in `ToolDef::new`, and add:

```rust
    /// A declared-but-not-yet-implemented tool. Calling it returns an error
    /// that names the milestone, so no caller mistakes it for a real result.
    pub fn planned(
        name: impl Into<String>,
        description: impl Into<String>,
        requires_approval: bool,
        milestone: &'static str,
    ) -> Self {
        let name = name.into();
        let err_name = name.clone();
        Self {
            name,
            description: description.into(),
            requires_approval,
            status: ToolStatus::Planned { milestone },
            handler: Arc::new(move |_| {
                anyhow::bail!(
                    "tool '{}' is not implemented yet (planned for {}: native runtime)",
                    err_name,
                    milestone
                )
            }),
        }
    }
```

Add to `impl ToolRegistry`:

```rust
    pub fn describe(&self) -> serde_json::Value {
        let rows: Vec<serde_json::Value> = self
            .list()
            .iter()
            .filter_map(|name| self.tools.get(name))
            .map(|t| {
                let (status, milestone) = match t.status {
                    ToolStatus::Implemented => ("implemented", None),
                    ToolStatus::Planned { milestone } => ("planned", Some(milestone)),
                };
                serde_json::json!({
                    "name": t.name,
                    "description": t.description,
                    "requires_approval": t.requires_approval,
                    "status": status,
                    "milestone": milestone,
                })
            })
            .collect();
        serde_json::Value::Array(rows)
    }
```

Replace `default_registry()` body:

```rust
pub fn default_registry() -> ToolRegistry {
    let mut registry = ToolRegistry::default();
    registry.register(ToolDef::planned("bash", "Run a shell command inside the worktree", true, "M2"));
    registry.register(ToolDef::planned("read_file", "Read a file window from the workspace", false, "M2"));
    registry.register(ToolDef::planned("search", "Search the workspace and summarize matches", false, "M2"));
    registry.register(ToolDef::planned("todo", "Maintain the turn plan", false, "M2"));
    registry
}
```

Replace the approval branch in `call_tool`:

```rust
        if tool.requires_approval {
            // No approver is wired into the headless loop yet: deny by default
            // (an unanswerable approval is a denial — spec §3.4).
            let ev = ThreadEvent::new(
                &self.card_id,
                ThreadEventKind::ApprovalRequested,
                "agent-loop",
                format!("Approval for tool '{}' denied: no approver configured", name),
                Some(serde_json::json!({ "tool": name, "approved": false, "reason": "no_approver" })),
            );
            let _ = append_event(&self.card_id, &ev);
            anyhow::bail!("approval required for tool '{}': no approver configured", name);
        }
```

Update the module doc comment's tool line to: `//! - **Tool registry** = named tools with approval seam (built-ins are planned for M2; see ToolStatus).`

- [ ] **Step 4: Update the three surfaces to use `describe()`**

`barkcli-core/src/mcp.rs` `tool_agent_loop_tools`:
```rust
    fn tool_agent_loop_tools(&self, _args: Value) -> Result<Value> {
        let registry = crate::agent::agent_loop::default_registry();
        Ok(serde_json::json!({ "tools": registry.describe() }))
    }
```
`barkcli-server/src/lib.rs` `agent_loop_tools_handler`:
```rust
async fn agent_loop_tools_handler() -> Result<Json<serde_json::Value>, ServerError> {
    let registry = barkcli_core::agent::agent_loop::default_registry();
    Ok(Json(serde_json::json!({ "tools": registry.describe() })))
}
```
`barkcli-core/src/commands/agent_loop_cmd.rs` `tools()`:
```rust
fn tools() -> Result<()> {
    let registry = crate::agent::agent_loop::default_registry();
    for name in registry.list() {
        if let Some(tool) = registry.get(&name) {
            let status = match tool.status {
                crate::agent::agent_loop::ToolStatus::Implemented => "implemented".to_string(),
                crate::agent::agent_loop::ToolStatus::Planned { milestone } => format!("planned ({milestone})"),
            };
            println!("  {} — {} (approval={}, {})", name, tool.description, tool.requires_approval, status);
        }
    }
    Ok(())
}
```
Then check the web client: `grep -rn "agent-loop/tools" web/src`. If a consumer reads `tools` as `string[]`, change it to read `tools.map(t => t.name)` and render a "planned" badge; add/adjust its vitest.

- [ ] **Step 5: Run tests**

Run: `cargo test -p barkcli-core --lib agent::agent_loop && cargo test -p barkcli-server && npm --prefix web test -- --run`
Expected: all PASS.

- [ ] **Step 6: Commit**

```bash
git add barkcli-core/src/agent/agent_loop.rs barkcli-core/src/commands/agent_loop_cmd.rs barkcli-core/src/mcp.rs barkcli-server/src/lib.rs web/src
BARK_NO_AUTO_UPDATE=1 git commit -m "fix(agent-loop): mark built-in tools planned and deny unapproved calls

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: Steering and input are honest about delivery

**Files:**
- Modify: `barkcli-core/src/runtime/provider.rs` (`ProviderCapabilities` L14-36; fake handle `send`/`steer` L500-506; tests)
- Modify: `barkcli-core/src/runtime/providers.rs:641-646` (`CliHandle::send`/`steer`)
- Modify: `barkcli-server/src/lib.rs:9974-9999` (`session_steer_handler`) and its tests module (L10122+)

**Interfaces:**
- Produces: `ProviderCapabilities { live_input: bool, .. }` (serde default `false`); `RunHandle::send/steer` return `Err` whose message starts with `"live input not supported"` for handles without an input channel; steer endpoint JSON `{ "ok": true, "delivered": false, "reason": String, "session_id", "guidance" }`.

- [ ] **Step 1: Write the failing tests**

In `barkcli-core/src/runtime/providers.rs` `#[cfg(test)] mod tests` (create the module if absent) add a unit test on the error helper you will add:

```rust
    #[test]
    fn unsupported_live_input_error_is_explicit() {
        let err = super::live_input_unsupported("claude").unwrap_err();
        let msg = err.to_string();
        assert!(msg.starts_with("live input not supported"), "got: {msg}");
        assert!(msg.contains("claude"));
    }

    #[test]
    fn cli_providers_do_not_advertise_live_input() {
        for adapter in crate::runtime::provider::ProviderRegistry::standard().all() {
            assert!(!adapter.capabilities().live_input, "{} claims live input", adapter.id());
        }
    }
```

If `ProviderRegistry` has no `all()` accessor, use the existing iterator/list method (check `provider.rs:93-157`) — do not add a second accessor if one exists.

In `barkcli-server/src/lib.rs` tests module add (follow the existing test style there — they build the router with a temp project; reuse its helper):

```rust
    #[test]
    fn steer_reports_not_delivered() {
        let body = steer_response_body("sess-x", "focus on tests");
        assert_eq!(body["delivered"], false);
        assert!(body["reason"].as_str().unwrap().contains("no live input channel"));
        assert_eq!(body["guidance"], "focus on tests");
    }
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test -p barkcli-core --lib runtime::providers && cargo test -p barkcli-server steer_reports_not_delivered`
Expected: compile errors (`live_input_unsupported`, `live_input`, `steer_response_body` missing).

- [ ] **Step 3: Implement**

`provider.rs` — add to `ProviderCapabilities`:
```rust
    /// True only when a running handle can receive input/steering live.
    /// One-shot CLI launches (stdin closed) must leave this false.
    #[serde(default)]
    pub live_input: bool,
```
Fix every struct literal of `ProviderCapabilities` (`cargo build` lists them) with `live_input: false`.

`providers.rs` — add near `spawn_cli`:
```rust
pub(crate) fn live_input_unsupported(provider: &str) -> Result<()> {
    Err(anyhow!(
        "live input not supported by '{}': the agent was started one-shot with no input channel",
        provider
    ))
}
```
Store the provider id on `CliHandle` (add `provider: String`, set from `req.provider` in `spawn_cli`) and replace:
```rust
    fn send(&self, _input: &str) -> Result<()> {
        live_input_unsupported(&self.provider)
    }
    fn steer(&self, _text: &str) -> Result<()> {
        live_input_unsupported(&self.provider)
    }
```
In `provider.rs` fake handle, make `send`/`steer` return `Err(anyhow!("live input not supported by 'fake'"))`.

`barkcli-server/src/lib.rs` — extract and use:
```rust
fn steer_response_body(session_id: &str, guidance: &str) -> serde_json::Value {
    serde_json::json!({
        "ok": true,
        "delivered": false,
        "reason": "no live input channel to the running agent; guidance recorded in the thread for the next run",
        "session_id": session_id,
        "guidance": guidance,
    })
}
```
and end `session_steer_handler` with `Ok(Json(steer_response_body(&session_id, &req.guidance)))`.

- [ ] **Step 4: Run tests**

Run: `cargo test --workspace`
Expected: PASS (768 + new).

- [ ] **Step 5: Commit**

```bash
git add barkcli-core/src/runtime barkcli-server/src/lib.rs
BARK_NO_AUTO_UPDATE=1 git commit -m "fix(runtime): report steering as not delivered instead of silent Ok

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: ACP server stops echoing prompts

**Files:**
- Modify: `barkcli-protocol/src/cli.rs` (HELP L7-16, `DemoRuntime` L33-46; add tests)

**Interfaces:**
- Produces: `barkcli acp --demo '<session/prompt request>'` prints a JSON-RPC error `{code:-32000, message: "native runtime not available yet (planned for M2) …"}`.

- [ ] **Step 1: Write the failing test** — append to `cli.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp::{decode_request, BarkAcpServer};

    #[test]
    fn prompt_returns_error_not_echo() {
        let mut server = BarkAcpServer::new(DemoRuntime);
        let new = decode_request(r#"{"jsonrpc":"2.0","id":1,"method":"session/new","params":{}}"#).unwrap();
        let created = serde_json::to_value(server.handle(new)).unwrap();
        let session = created["result"]["sessionId"].as_str().unwrap_or("session-1").to_string();
        let line = format!(
            r#"{{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{{"sessionId":"{session}","prompt":"hello"}}}}"#
        );
        let resp = serde_json::to_value(server.handle(decode_request(&line).unwrap())).unwrap();
        assert!(resp.get("result").is_none() || resp["result"].is_null(), "must not succeed: {resp}");
        assert_eq!(resp["error"]["code"], -32000);
        assert!(resp["error"]["message"].as_str().unwrap().contains("not available yet"));
    }
}
```

Before running, read `barkcli-protocol/src/acp.rs:75-98` and adjust the `session/new` result key and `session/prompt` param names in the test to match the server exactly.

- [ ] **Step 2: Run** `cargo test -p barkcli-protocol` — Expected: FAIL (echo returns `result.updates`).

- [ ] **Step 3: Implement** — replace `DemoRuntime::prompt`:

```rust
    fn prompt(&self, _session: &str, _text: &str) -> Result<Vec<crate::acp::SessionUpdate>> {
        anyhow::bail!(
            "native runtime not available yet (planned for M2); barkcli acp currently supports initialize/session lifecycle only"
        )
    }
```
Replace the HELP body's last two lines with:
```
Status: protocol handshake and sessions only. Prompts return an error until the
native runtime ships (M2). Do not register this as a working agent yet.
```

- [ ] **Step 4: Run** `cargo test -p barkcli-protocol` — Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add barkcli-protocol/src/cli.rs
BARK_NO_AUTO_UPDATE=1 git commit -m "fix(acp): return explicit error instead of echoing prompts

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: Delete uncompiled code

**Files:**
- Delete: `barkcli-core/src/plugin/` (8 files), `barkcli-core/src/threads/subagent.rs`, `barkcli-core/src/threads/timeline.rs`, `barkcli-core/src/commands/plugins.rs`

**Interfaces:** none (none of these are declared modules; the build does not see them).

- [ ] **Step 1: Prove they are not compiled**

Run:
```bash
grep -n "mod plugin" barkcli-core/src/lib.rs; grep -n "mod subagent\|mod timeline" barkcli-core/src/threads/mod.rs; grep -n "mod plugins" barkcli-core/src/commands/mod.rs
```
Expected: no output. If any line prints, STOP — that file is live; leave it and note it in the task report.

- [ ] **Step 2: Find documentation references**

Run: `grep -rn "src/plugin/\|threads/subagent.rs\|threads/timeline.rs\|commands/plugins.rs" --include=*.md . | grep -v node_modules | grep -v "docs/research\|docs/superpowers"`
For each hit in README/docs, remove the claim or reword it to "planned (M1: kernel registry)".

- [ ] **Step 3: Delete and build**

```bash
git rm -r barkcli-core/src/plugin barkcli-core/src/threads/subagent.rs barkcli-core/src/threads/timeline.rs barkcli-core/src/commands/plugins.rs
cargo build --workspace && cargo test --workspace
```
Expected: build succeeds; tests PASS with the same count as before this task.

- [ ] **Step 4: Commit**

```bash
git add -A barkcli-core/src README.md docs
BARK_NO_AUTO_UPDATE=1 git commit -m "chore(core): delete uncompiled plugin, subagent, timeline and plugins modules

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: Claims manifest + checker wired into the site build

**Files:**
- Create: `landing-next/src/lib/claims.json`
- Create: `landing-next/scripts/check-claims.mjs`
- Create: `landing-next/scripts/check-claims.test.mjs`
- Modify: `landing-next/package.json` (scripts)
- Modify: `landing-next/src/lib/features.ts` (export `claimFor`)
- Modify: `landing-next/src/app/features/page.tsx` (~L115 badge) and `landing-next/src/app/features/[slug]/page.tsx` (~L128 badge)

**Interfaces:**
- Produces: `claims.json` shape `{ [slug]: { status: "shipped"|"partial"|"planned", code: string[], tests: {file: string, name: string}[], gap?: string, milestone?: "M0"|"M1"|"M2"|"M3"|"M4"|"M5" } }`; `export function checkClaims({ repoRoot, featuresSource, claims }): string[]` (error messages; empty = pass); `export function claimFor(slug: string): Claim` in `features.ts`.
- Rules: `shipped` ⇒ ≥1 code path and ≥1 test; `partial` ⇒ ≥1 code path and non-empty `gap`; `planned` ⇒ `milestone`. Every code path and test file must exist relative to repo root; every test `name` must appear verbatim in its file. Every `slug:` in `features.ts` must have exactly one entry and vice versa.

- [ ] **Step 1: Write the failing tests** — `landing-next/scripts/check-claims.test.mjs`:

```js
import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, writeFileSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { checkClaims } from "./check-claims.mjs";

function repo() {
  const root = mkdtempSync(join(tmpdir(), "claims-"));
  mkdirSync(join(root, "src"), { recursive: true });
  writeFileSync(join(root, "src/mem.rs"), "fn store() {}\n#[test]\nfn stores_items() {}\n");
  return root;
}
const features = `export const FEATURES_DATA = [ { slug: "memory", title: "M" }, { slug: "brain", title: "B" } ];`;

test("passes when every slug has a valid claim", () => {
  const root = repo();
  const claims = {
    memory: { status: "shipped", code: ["src/mem.rs"], tests: [{ file: "src/mem.rs", name: "stores_items" }] },
    brain: { status: "planned", code: [], tests: [], milestone: "M4" },
  };
  assert.deepEqual(checkClaims({ repoRoot: root, featuresSource: features, claims }), []);
});

test("fails on missing claim, missing path and missing test name", () => {
  const root = repo();
  const claims = {
    memory: { status: "shipped", code: ["src/gone.rs"], tests: [{ file: "src/mem.rs", name: "renamed_test" }] },
  };
  const errors = checkClaims({ repoRoot: root, featuresSource: features, claims });
  assert.ok(errors.some((e) => e.includes("brain") && e.includes("no claim")), errors.join("\n"));
  assert.ok(errors.some((e) => e.includes("src/gone.rs")), errors.join("\n"));
  assert.ok(errors.some((e) => e.includes("renamed_test")), errors.join("\n"));
});

test("enforces status rules", () => {
  const root = repo();
  const claims = {
    memory: { status: "shipped", code: ["src/mem.rs"], tests: [] },
    brain: { status: "partial", code: ["src/mem.rs"], tests: [] },
  };
  const errors = checkClaims({ repoRoot: root, featuresSource: features, claims });
  assert.ok(errors.some((e) => e.includes("memory") && e.includes("at least one test")));
  assert.ok(errors.some((e) => e.includes("brain") && e.includes("gap")));
});

test("flags claims for slugs that no longer exist", () => {
  const root = repo();
  const claims = {
    memory: { status: "planned", code: [], tests: [], milestone: "M4" },
    brain: { status: "planned", code: [], tests: [], milestone: "M4" },
    ghost: { status: "planned", code: [], tests: [], milestone: "M5" },
  };
  const errors = checkClaims({ repoRoot: root, featuresSource: features, claims });
  assert.ok(errors.some((e) => e.includes("ghost") && e.includes("not in features.ts")));
});
```

- [ ] **Step 2: Run** `node --test landing-next/scripts/check-claims.test.mjs` — Expected: FAIL (`Cannot find module ./check-claims.mjs`).

- [ ] **Step 3: Implement** `landing-next/scripts/check-claims.mjs`:

```js
#!/usr/bin/env node
// Fails the site build when a feature claim is not backed by real code and tests.
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const STATUSES = new Set(["shipped", "partial", "planned"]);
const MILESTONES = new Set(["M0", "M1", "M2", "M3", "M4", "M5"]);

export function checkClaims({ repoRoot, featuresSource, claims }) {
  const errors = [];
  const slugs = [...featuresSource.matchAll(/slug:\s*"([^"]+)"/g)].map((m) => m[1]);
  for (const slug of slugs) {
    if (!claims[slug]) errors.push(`${slug}: no claim entry in claims.json`);
  }
  for (const [slug, claim] of Object.entries(claims)) {
    if (!slugs.includes(slug)) errors.push(`${slug}: claim exists but slug is not in features.ts`);
    if (!STATUSES.has(claim.status)) {
      errors.push(`${slug}: invalid status '${claim.status}'`);
      continue;
    }
    const code = claim.code ?? [];
    const tests = claim.tests ?? [];
    if (claim.status !== "planned" && code.length === 0) errors.push(`${slug}: ${claim.status} needs at least one code path`);
    if (claim.status === "shipped" && tests.length === 0) errors.push(`${slug}: shipped needs at least one test`);
    if (claim.status === "partial" && !claim.gap) errors.push(`${slug}: partial needs a 'gap' describing what is missing`);
    if (claim.status === "planned" && !MILESTONES.has(claim.milestone)) errors.push(`${slug}: planned needs milestone M0-M5`);
    for (const p of code) {
      if (!existsSync(join(repoRoot, p))) errors.push(`${slug}: code path does not exist: ${p}`);
    }
    for (const t of tests) {
      const file = join(repoRoot, t.file);
      if (!existsSync(file)) {
        errors.push(`${slug}: test file does not exist: ${t.file}`);
      } else if (!readFileSync(file, "utf8").includes(t.name)) {
        errors.push(`${slug}: test '${t.name}' not found in ${t.file}`);
      }
    }
  }
  return errors;
}

const isMain = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const here = dirname(fileURLToPath(import.meta.url));
  const repoRoot = resolve(here, "..", "..");
  const featuresSource = readFileSync(join(here, "..", "src", "lib", "features.ts"), "utf8");
  const claims = JSON.parse(readFileSync(join(here, "..", "src", "lib", "claims.json"), "utf8"));
  const errors = checkClaims({ repoRoot, featuresSource, claims });
  if (errors.length) {
    console.error(`claims check failed (${errors.length}):\n- ${errors.join("\n- ")}`);
    process.exit(1);
  }
  console.log(`claims check passed (${Object.keys(claims).length} features)`);
}
```

- [ ] **Step 4: Run** `node --test landing-next/scripts/check-claims.test.mjs` — Expected: 4 PASS.

- [ ] **Step 5: Wire into the build** — in `landing-next/package.json` scripts add:

```json
    "check:claims": "node scripts/check-claims.mjs",
    "test:claims": "node --test scripts/check-claims.test.mjs",
    "prebuild": "node scripts/check-claims.mjs",
```

Seed `landing-next/src/lib/claims.json` with every slug from `features.ts` as `{"status":"planned","code":[],"tests":[],"milestone":"M0"}` (Task 6 fills real values). Get the slugs with:
`grep -oE 'slug: "[^"]+"' landing-next/src/lib/features.ts`

In `features.ts` add (confirm `"resolveJsonModule": true` in `landing-next/tsconfig.json`; add it if missing):

```ts
import claimsJson from "./claims.json";

export type ClaimStatus = "shipped" | "partial" | "planned";
export interface Claim {
  status: ClaimStatus;
  code: string[];
  tests: { file: string; name: string }[];
  gap?: string;
  milestone?: string;
}
const CLAIMS = claimsJson as Record<string, Claim>;
export function claimFor(slug: string): Claim {
  return CLAIMS[slug] ?? { status: "planned", code: [], tests: [], milestone: "M0" };
}
```

Badge in `features/page.tsx` next to `{feat.title}` (~L115) and in `[slug]/page.tsx` under the `<h1>` (~L128):

```tsx
{claimFor(feat.slug).status !== "shipped" && (
  <span className="ml-2 rounded border border-white/10 px-1.5 py-0.5 text-[10px] uppercase tracking-wide text-white/50">
    {claimFor(feat.slug).status === "partial" ? "Partial" : `Planned · ${claimFor(feat.slug).milestone}`}
  </span>
)}
```
(use `feature.slug` in the slug page). Graphite only — no accent color (DESIGN.md).

- [ ] **Step 6: Verify the build** — `npm --prefix landing-next run build` — Expected: "claims check passed (14 features)" then a successful static export.

- [ ] **Step 7: Commit**

```bash
git add landing-next/scripts landing-next/src/lib landing-next/src/app/features landing-next/package.json landing-next/tsconfig.json
BARK_NO_AUTO_UPDATE=1 git commit -m "feat(site): claims manifest and build-time checker for feature honesty

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: Claims audit — classify all 14 website features

**Files:**
- Modify: `landing-next/src/lib/claims.json`
- Create: `docs/claims-audit.md`
- Modify (only where copy overclaims): `landing-next/src/lib/features.ts`, `README.md`

**Interfaces:** Consumes Task 5 schema. Use skill `docs-truth-sync`.

- [ ] **Step 1: Audit each feature.** For each slug in `features.ts` (collective-memory, real-local-agent-chat, quick-open, automations, mind, skills, board-traceability, agent-queue, memory, codebase-brain, continuous-releases, threads-timeline, inbuilt-browser, delivery-analytics, worktree-cleanup — use the actual slugs from the grep), do:
  1. List every concrete claim in `description`, `capabilities`, `cliExamples`, `architecture`.
  2. For each claim find the implementing code: `grep -rn "<keyword>" barkcli-*/src web/src` and the evidence ledger §7.
  3. Run the claimed CLI example in a scratch repo (`mktemp -d && cd && git init && barkcli init`) and record whether it works.
  4. Find a test that exercises it: `grep -rn "fn .*<keyword>" barkcli-*/src barkcli-*/tests` or `web/src/**/*.test.tsx`.
  5. Classify: **shipped** (works + test exists), **partial** (some claims work; write the precise `gap`), **planned** (does not work; set `milestone` from the roadmap — native agent/runtime claims → M2, context → M3, memory/brain → M4).

- [ ] **Step 2: Record the audit** in `docs/claims-audit.md` as a table: `slug | status | claims verified | claims not verified | code | tests | gap/milestone`, plus the date and commit SHA.

- [ ] **Step 3: Fix overclaiming copy.** Any `capabilities`/`cliExamples`/`architecture` line that is not true today: delete it, or reword it as planned ("Planned (M4): …"). Fake `output` strings in `cliExamples` that the CLI does not actually print must be replaced with real output captured in Step 1.3. Apply the same corrections to the matching README sections.

- [ ] **Step 4: Fill `claims.json`** with the real classification, code paths and test names.

- [ ] **Step 5: Verify** — `npm --prefix landing-next run build && npm --prefix landing-next run test:claims` — Expected: pass.

- [ ] **Step 6: Commit**

```bash
git add landing-next/src/lib docs/claims-audit.md README.md
BARK_NO_AUTO_UPDATE=1 git commit -m "docs: audit all website feature claims against code and tests

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 7: Benchmark baseline infrastructure (Harbor) + tested summarizer

**Files:**
- Create: `bench/README.md`, `bench/pyproject.toml`, `bench/.gitignore`
- Create: `bench/barkcli_bench/__init__.py`, `bench/barkcli_bench/summarize.py`, `bench/barkcli_bench/dsh_agent.py`, `bench/barkcli_bench/dsh_driver.py`
- Create: `bench/tests/test_summarize.py`
- Create: `bench/manifests/m0-dev-baseline.toml`
- Create: `bench/scripts/run_arm.sh`

**Interfaces:**
- Produces: `summarize(trials: list[dict]) -> dict` where each trial is `{"task": str, "trial": int, "reward": float | None, "status": "ok"|"error"|"timeout"}`; returns `{"tasks": int, "trials": int, "pass_at_1": float, "pass_at_k": float, "pass_hat_k": float, "ci95": [lo, hi], "per_task": {task: mean}}`. Errors/timeouts/None rewards count as 0. CI = task-level bootstrap (10,000 resamples, fixed seed 0).
- CLI: `python -m barkcli_bench.summarize <results.jsonl>` prints the dict as JSON.

- [ ] **Step 1: Write the failing tests** — `bench/tests/test_summarize.py`:

```python
from barkcli_bench.summarize import summarize


def t(task, trial, reward, status="ok"):
    return {"task": task, "trial": trial, "reward": reward, "status": status}


def test_errors_and_timeouts_count_as_zero():
    trials = [t("a", 0, 1.0), t("a", 1, None, "error"), t("b", 0, 1.0), t("b", 1, 1.0, "timeout")]
    s = summarize(trials)
    assert s["trials"] == 4
    assert s["per_task"] == {"a": 0.5, "b": 0.5}
    assert s["pass_at_1"] == 0.5


def test_pass_at_k_and_pass_hat_k():
    trials = [t("a", 0, 1.0), t("a", 1, 0.0), t("b", 0, 0.0), t("b", 1, 0.0), t("c", 0, 1.0), t("c", 1, 1.0)]
    s = summarize(trials)
    assert abs(s["pass_at_k"] - 2 / 3) < 1e-9   # a and c solved at least once
    assert abs(s["pass_hat_k"] - 1 / 3) < 1e-9  # only c solved every time


def test_ci_brackets_point_estimate_and_is_deterministic():
    trials = [t(f"task{i}", j, float((i + j) % 2)) for i in range(20) for j in range(3)]
    s1, s2 = summarize(trials), summarize(trials)
    lo, hi = s1["ci95"]
    assert lo <= s1["pass_at_1"] <= hi
    assert s1["ci95"] == s2["ci95"]
```

- [ ] **Step 2: Run** `cd bench && python -m pytest -q` — Expected: FAIL (`ModuleNotFoundError: barkcli_bench`).

- [ ] **Step 3: Implement** `bench/pyproject.toml`:

```toml
[project]
name = "barkcli-bench"
version = "0.1.0"
requires-python = ">=3.10"
dependencies = []

[project.optional-dependencies]
dev = ["pytest>=8"]

[tool.setuptools]
packages = ["barkcli_bench"]

[tool.pytest.ini_options]
pythonpath = ["."]
testpaths = ["tests"]
```

`bench/barkcli_bench/__init__.py`: empty. `bench/barkcli_bench/summarize.py`:

```python
"""Summarize Harbor trial results. Errors and timeouts score 0 (Terminal-Bench rule)."""
from __future__ import annotations

import json
import random
import sys
from collections import defaultdict


def _score(trial: dict) -> float:
    if trial.get("status") != "ok" or trial.get("reward") is None:
        return 0.0
    return float(trial["reward"])


def summarize(trials: list[dict], resamples: int = 10_000, seed: int = 0) -> dict:
    by_task: dict[str, list[float]] = defaultdict(list)
    for trial in trials:
        by_task[trial["task"]].append(_score(trial))
    tasks = sorted(by_task)
    if not tasks:
        return {"tasks": 0, "trials": 0, "pass_at_1": 0.0, "pass_at_k": 0.0,
                "pass_hat_k": 0.0, "ci95": [0.0, 0.0], "per_task": {}}
    per_task = {task: sum(v) / len(v) for task, v in ((t, by_task[t]) for t in tasks)}
    means = [per_task[t] for t in tasks]
    pass_at_1 = sum(means) / len(means)
    pass_at_k = sum(1 for t in tasks if max(by_task[t]) >= 1.0) / len(tasks)
    pass_hat_k = sum(1 for t in tasks if min(by_task[t]) >= 1.0) / len(tasks)
    rng = random.Random(seed)
    boots = sorted(
        sum(rng.choice(means) for _ in means) / len(means) for _ in range(resamples)
    )
    lo = boots[int(0.025 * resamples)]
    hi = boots[min(int(0.975 * resamples), resamples - 1)]
    return {"tasks": len(tasks), "trials": len(trials), "pass_at_1": pass_at_1,
            "pass_at_k": pass_at_k, "pass_hat_k": pass_hat_k, "ci95": [lo, hi],
            "per_task": per_task}


def main(path: str) -> None:
    with open(path, encoding="utf-8") as fh:
        trials = [json.loads(line) for line in fh if line.strip()]
    print(json.dumps(summarize(trials), indent=2, sort_keys=True))


if __name__ == "__main__":
    main(sys.argv[1])
```

- [ ] **Step 4: Run** `cd bench && python -m pytest -q` — Expected: 3 passed.

- [ ] **Step 5: Verify external APIs before writing adapters** (research could not confirm exact names). Run and paste the output into `bench/README.md` under "Verified APIs":

```bash
python -m venv bench/.venv && . bench/.venv/bin/activate
pip install harbor deepseek-harness-sdk   # if 'harbor' is not the package name, follow https://docs.harborframework.com
harbor --version && harbor datasets list | grep -i terminal-bench
python -c "import inspect, harbor.agents.installed.base as b; print(inspect.getsource(b.BaseInstalledAgent)[:3000])"
pip show -f deepseek-harness-sdk | grep -E "__init__|\.py$" | head -20
```
Also read https://api-docs.deepseek.com/guides/thinking_mode and /guides/anthropic_api from a network without the corporate proxy and record the confirmed model id, effort parameter and `reasoning_content` rule in `bench/README.md`. Record the exact TB 2.x/3.0 dataset id (e.g. `terminal-bench/terminal-bench@2.0`) from `harbor datasets list`.

- [ ] **Step 6: Write the dsh adapter** using the names confirmed in Step 5. `bench/barkcli_bench/dsh_driver.py` (runs inside the task container):

```python
"""Drive DeepSeek Harness on one task instruction. Runs inside the Harbor container."""
import os
import sys
import uuid

from deepseek_harness import DeepSeekHarness  # confirm module/class name from Step 5


def main() -> int:
    instruction = sys.stdin.read()
    harness = DeepSeekHarness(
        provider="deepseek-official",
        model=os.environ["DSH_MODEL"],
        profile="sdk-minimal",
        cwd=os.environ.get("TASK_CWD", "/app"),
        dsh_home=f"/tmp/dsh-home-{uuid.uuid4().hex}",
        session_id=uuid.uuid4().hex,
        config={"reasoningEffort": "max", "dsh_session_log": {"enabled": False}},
    )
    harness.run(instruction)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
```

`bench/barkcli_bench/dsh_agent.py`:

```python
"""Harbor installed-agent adapter for DeepSeek Harness (dsh)."""
from pathlib import Path

from harbor.agents.installed.base import BaseInstalledAgent, with_prompt_template  # confirm in Step 5

DRIVER = (Path(__file__).parent / "dsh_driver.py").read_text(encoding="utf-8")


class DshAgent(BaseInstalledAgent):
    @staticmethod
    def name() -> str:
        return "dsh"

    async def install(self, environment) -> None:
        await self.exec_as_root(environment, "pip install --quiet deepseek-harness-sdk")
        await self.exec_as_root(
            environment, f"cat > /opt/dsh_driver.py <<'PY'\n{DRIVER}\nPY"
        )

    @with_prompt_template
    async def run(self, instruction: str, environment, context) -> None:
        await self.exec_as_agent(
            environment,
            "python /opt/dsh_driver.py",
            stdin=instruction,
            env={"DSH_MODEL": self.model_name, "DEEPSEEK_API_KEY": self.env["DEEPSEEK_API_KEY"]},
        )
```
Adjust parameter names (`stdin`, `env`, `self.model_name`, `self.env`) to the verified `BaseInstalledAgent` API — keep the behavior identical.

- [ ] **Step 7: Manifest and runner.** `bench/manifests/m0-dev-baseline.toml`:

```toml
# Preregistered before running. Do not edit after the first trial starts.
name = "m0-dev-baseline"
dataset = "terminal-bench/terminal-bench@2.0"   # replace with the id recorded in Step 5; NEVER 4.1
model = "deepseek-v4-flash"                     # dated snapshot recorded in README Step 5
effort = "max"
trials_per_task = 3
environment = "modal"
timeouts = "dataset defaults"
web_search = false
budget_usd_per_arm = 150
errors_score_zero = true
infra_rerun_rule = "rerun a trial only if Harbor reports an environment build failure before the agent starts; same rule for all arms"

[arms.claude-code]
agent = "claude-code"
env = { ANTHROPIC_BASE_URL = "https://api.deepseek.com/anthropic", ANTHROPIC_MODEL = "deepseek-v4-flash", ANTHROPIC_SMALL_FAST_MODEL = "deepseek-v4-flash" }

[arms.dsh]
agent = "barkcli_bench.dsh_agent:DshAgent"
```

`bench/scripts/run_arm.sh`:

```bash
#!/usr/bin/env bash
# Usage: bench/scripts/run_arm.sh <claude-code|dsh> <dataset-id> <model>
set -euo pipefail
arm="$1"; dataset="$2"; model="$3"
out="bench/results/$(date -u +%Y%m%dT%H%M%SZ)-${arm}"
mkdir -p "$out"
case "$arm" in
  claude-code)
    ANTHROPIC_BASE_URL="https://api.deepseek.com/anthropic" ANTHROPIC_AUTH_TOKEN="${DEEPSEEK_API_KEY:?}" \
    harbor run -d "$dataset" -a claude-code -m "$model" -k 3 -e modal --effort max -o "$out" ;;
  dsh)
    harbor run -d "$dataset" -a barkcli_bench.dsh_agent:DshAgent -m "$model" -k 3 -e modal \
      --ae DEEPSEEK_API_KEY="${DEEPSEEK_API_KEY:?}" -o "$out" ;;
  *) echo "unknown arm: $arm" >&2; exit 2 ;;
esac
echo "results in $out"
```
`chmod +x bench/scripts/run_arm.sh`. Align flags (`-o`, `--effort`, `--ae`) with `harbor run --help` from Step 5. `bench/.gitignore`: `.venv/`, `results/*/` raw trial dirs, keep `results/*.json` summaries.

- [ ] **Step 8: Smoke test** (requires the user's `DEEPSEEK_API_KEY` and Modal account — ask the user before spending):

```bash
harbor run -t hello-world/hello-world -a claude-code -m deepseek-v4-flash -e modal
harbor run -t hello-world/hello-world -a barkcli_bench.dsh_agent:DshAgent -m deepseek-v4-flash -e modal
```
Expected: both complete with reward 1.0.

- [ ] **Step 9: Write `bench/README.md`** — purpose, dev-set-only rule, verified API notes (Step 5), how to run each arm, how to summarize (`python -m barkcli_bench.summarize results.jsonl`), and the cost cap per arm. Link the spec §9 and evidence §6.

- [ ] **Step 10: Commit**

```bash
git add bench
BARK_NO_AUTO_UPDATE=1 git commit -m "feat(bench): Harbor baseline arms for Claude Code and dsh with tested summarizer

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 8: Run the dev-set baseline and close M0

**Files:**
- Create: `bench/results/m0-dev-baseline-claude-code.json`, `bench/results/m0-dev-baseline-dsh.json`
- Modify: `tasks/harness-v1-roadmap.md` (tick M0), `docs/superpowers/specs/2026-12-03-best-in-class-harness-design.md` §9 (dev set wording), `README.md` (honest-status notes for agent loop, steer, ACP)

- [ ] **Step 1: Get explicit user approval for spend** (≈ $150 per arm cap from the manifest). Do not run without it.
- [ ] **Step 2: Run both arms**, interleaved (start claude-code, then dsh, alternating batches if Harbor supports `--n-tasks` sharding): `bench/scripts/run_arm.sh claude-code <dataset> <model>` and `bench/scripts/run_arm.sh dsh <dataset> <model>`.
- [ ] **Step 3: Convert Harbor output to `results.jsonl`** (one `{"task","trial","reward","status"}` per line — map Harbor's per-trial result file fields; errored trials → `status:"error"`), then `python -m barkcli_bench.summarize` → save JSON to `bench/results/m0-dev-baseline-<arm>.json` including token usage and cost totals from Harbor's job summary.
- [ ] **Step 4: Confirm dev-set hygiene** — `grep -rn "4.1" bench/results bench/manifests` must show no run against `terminal-bench@4.1.0` or `terminal-bench-cpu@4.1.0` (spec §9 already excludes them).
- [ ] **Step 5: Full verification** (skill `superpowers:verification-before-completion`):

```bash
cargo test --workspace
npm --prefix web test -- --run
npm --prefix landing-next run build
cd bench && python -m pytest -q
```
Expected: all pass; record counts in the commit message.

- [ ] **Step 6: Deploy the Mac app** (AGENTS.md): `bash scripts/deploy_mac_app.sh` — Expected: script reports `/Applications/Bark.app` updated and verified.

- [ ] **Step 7: Tick M0 in `tasks/harness-v1-roadmap.md`, commit, then run `code-review` (medium) on the branch and `superpowers:finishing-a-development-branch`.**

```bash
git add bench/results tasks/harness-v1-roadmap.md docs/superpowers/specs README.md
git commit -m "chore(m0): record dev-set baselines and close M0

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```
