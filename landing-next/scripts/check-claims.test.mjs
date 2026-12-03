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
