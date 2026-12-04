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

import { checkBannedPhrases } from "./check-claims.mjs";

test("flags phrases the claims audit disproved, case-insensitively", () => {
  const errors = checkBannedPhrases([
    { file: "a.tsx", text: "Every run is a node in a Git-backed contribution graph." },
    { file: "b.md", text: "Assign roles (builder, Tester, reviewer)" },
    { file: "c.ts", text: "Honest copy only." },
  ]);
  assert.ok(errors.some((e) => e.includes("a.tsx") && e.toLowerCase().includes("git-backed contribution")), errors.join("\n"));
  assert.ok(errors.some((e) => e.includes("b.md")), errors.join("\n"));
  assert.ok(!errors.some((e) => e.includes("c.ts")));
});

// ── Recorded outputs + launch gate (launch Waves 1-3, Task 2) ──
import { checkRecordedOutputs, checkLaunch } from "./check-claims.mjs";

const featuresWithExamples = `export const FEATURES_DATA = [
  { slug: "memory", title: "M", cliExamples: [ { cmd: "barkcli memory search auth", desc: "d" }, { cmd: "git diff", desc: "d" } ] },
  { slug: "brain", title: "B", cliExamples: [ { cmd: "barkcli brain stats", desc: "d" } ] },
];`;

test("shipped pages need a recorded output for every barkcli example", () => {
  const claims = { memory: { status: "shipped" }, brain: { status: "partial" } };
  const errors = checkRecordedOutputs(featuresWithExamples, claims, {});
  assert.deepEqual(errors, ["memory: no recorded output for `barkcli memory search auth` (run scripts/record-feature-outputs.mjs memory)"]);
  assert.deepEqual(checkRecordedOutputs(featuresWithExamples, claims, { "barkcli memory search auth": { output: "x", recordedAt: "2026-12-04" } }), []);
});

test("hand-written example output is rejected", () => {
  const src = `export const FEATURES_DATA = [ { slug: "memory", cliExamples: [ { cmd: "barkcli x", output: "made up", desc: "d" } ] } ];`;
  const errors = checkRecordedOutputs(src, { memory: { status: "partial" } }, {});
  assert.ok(errors.some((e) => e.includes("hand-written output")), errors.join("\n"));
});

test("launch gate requires every feature shipped", () => {
  assert.deepEqual(checkLaunch({ a: { status: "shipped" }, b: { status: "shipped" } }), []);
  assert.deepEqual(checkLaunch({ a: { status: "shipped" }, b: { status: "partial" } }), ["b: not shipped (partial) — launch requires every feature shipped"]);
});

test("recorder parses examples with setup and live flags", async () => {
  const { examplesBySlug } = await import("./record-feature-outputs.mjs");
  const src = `export const FEATURES_DATA = [
  { slug: "a", cliExamples: [
      { cmd: "barkcli runs show \\"x\\"", desc: "d", setup: [
          "barkcli add \\"t\\"",
        ],
      },
      { cmd: "barkcli serve --open", desc: "d", live: true },
    ],
  },
];`;
  const ex = examplesBySlug(src).a;
  assert.equal(ex.length, 2);
  assert.deepEqual(ex[0], { cmd: 'barkcli runs show "x"', setup: ['barkcli add "t"'], live: false });
  assert.deepEqual(ex[1], { cmd: "barkcli serve --open", setup: [], live: true });
});

test("single-quoted examples are checked and parsed too", async () => {
  const src = `export const FEATURES_DATA = [ { slug: "memory", cliExamples: [ { cmd: 'barkcli memory search "auth"', desc: "d", setup: ['barkcli memory add "x"'] } ] } ];`;
  const errors = checkRecordedOutputs(src, { memory: { status: "shipped" } }, {});
  assert.deepEqual(errors, ['memory: no recorded output for `barkcli memory search "auth"` (run scripts/record-feature-outputs.mjs memory)']);
  const { examplesBySlug } = await import("./record-feature-outputs.mjs");
  assert.deepEqual(examplesBySlug(src).memory, [{ cmd: 'barkcli memory search "auth"', setup: ['barkcli memory add "x"'], live: false }]);
});

test("recorder decodes JS escapes in setup commands", async () => {
  const { examplesBySlug } = await import("./record-feature-outputs.mjs");
  const src = `export const FEATURES_DATA = [ { slug: "b", cliExamples: [ { cmd: "barkcli brain stats", desc: "d", setup: ["printf '{\\\\n  \\"w\\": 1\\\\n}\\\\n' > p.json"] } ] } ];`;
  assert.deepEqual(examplesBySlug(src).b[0].setup, [`printf '{\\n  "w": 1\\n}\\n' > p.json`]);
});

test("an example may skip recording only with a stated reason", () => {
  const withReason = `export const FEATURES_DATA = [ { slug: "chat", cliExamples: [ { cmd: "barkcli chat \\"hi\\"", desc: "d", unrecorded: "The reply comes from your own agent CLI." } ] } ];`;
  assert.deepEqual(checkRecordedOutputs(withReason, { chat: { status: "shipped" } }, {}), []);
  const emptyReason = `export const FEATURES_DATA = [ { slug: "chat", cliExamples: [ { cmd: "barkcli chat \\"hi\\"", desc: "d", unrecorded: "" } ] } ];`;
  assert.equal(checkRecordedOutputs(emptyReason, { chat: { status: "shipped" } }, {}).length, 1);
});

test("recorded outputs never contain a home directory or user path", async () => {
  const { readFileSync } = await import("node:fs");
  const recorded = JSON.parse(readFileSync(new URL("../src/lib/recorded-outputs.json", import.meta.url), "utf8"));
  for (const [cmd, { output }] of Object.entries(recorded)) {
    assert.ok(!/\/Users\/|\/home\/[a-z]/.test(output), `${cmd} leaks a local path`);
    const { userInfo } = await import("node:os");
    assert.ok(!output.includes(userInfo().username), `${cmd} leaks the local user name`);
  }
});

import { checkReadmeFeatures } from "./check-claims.mjs";

test("README must name every feature on the site", () => {
  const features = 'slug: "a",\n    title: "Agent Queue",\nslug: "b",\n    title: "Quick open & command runner",';
  assert.deepEqual(checkReadmeFeatures("## Agent Queue\n- Quick open & command runner", features), []);
  const errs = checkReadmeFeatures("## Agent Queue", features);
  assert.equal(errs.length, 1);
  assert.match(errs[0], /README does not mention "Quick open & command runner"/);
});
