// Accessibility primitive guardrails:
// - Every <main> landmark defines id="main-content" and tabIndex={-1}.
// - No raw overflow-x-auto container omits tabIndex={0} (use ScrollRegion).
// - RootLayout renders the skip-to-main-content link targeting #main-content.
// - Footer cookie modal uses NativeDialog and BenchmarkPlayground labels its textarea.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const srcRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "src");

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) walk(p, out);
    else if (/\.(tsx|ts)$/.test(name)) out.push(p);
  }
  return out;
}

const sourceFiles = walk(srcRoot);

test("every <main> landmark defines id='main-content' and tabIndex={-1}", () => {
  let mainCount = 0;
  for (const file of sourceFiles) {
    const text = readFileSync(file, "utf8");
    const rel = relative(srcRoot, file);
    const matches = [...text.matchAll(/<main\b[^>]*>/g)];
    for (const match of matches) {
      mainCount += 1;
      const tag = match[0];
      assert.match(tag, /\bid="main-content"/, `${rel}: <main> must define id="main-content"`);
      assert.match(tag, /\btabIndex=\{-1\}/, `${rel}: <main> must define tabIndex={-1}`);
    }
  }
  assert.ok(mainCount >= 9, `expected at least 9 <main> landmarks, found ${mainCount}`);
});

test("no raw overflow-x-auto container lacks tabIndex={0} or ScrollRegion", () => {
  const offenders = [];
  for (const file of sourceFiles) {
    const rel = relative(srcRoot, file);
    const text = readFileSync(file, "utf8");
    // Match JSX opening tags that contain overflow-x-auto
    const tagMatches = [...text.matchAll(/<[A-Za-z][A-Za-z0-9]*\b[^>]*overflow-x-auto[^>]*>/gs)];
    for (const match of tagMatches) {
      const tag = match[0];
      const isScrollRegionImpl = rel === join("components", "home", "primitives.tsx") && /\btabIndex=\{0\}/.test(tag);
      const hasTabIndex = /\btabIndex=\{0\}/.test(tag);
      if (!isScrollRegionImpl && !hasTabIndex) {
        offenders.push(`${rel}: ${tag.slice(0, 120).replace(/\s+/g, " ")}`);
      }
    }
  }
  assert.deepEqual(offenders, [], `Found unfocusable overflow-x-auto containers:\n${offenders.join("\n")}`);
});

test("RootLayout includes skip-to-main-content link", () => {
  const layout = readFileSync(join(srcRoot, "app", "layout.tsx"), "utf8");
  assert.match(layout, /href="#main-content"/, "RootLayout must link to #main-content");
  assert.match(layout, /Skip to main content/, "RootLayout must include 'Skip to main content' text");
});

test("Footer uses NativeDialog and BenchmarkPlayground labels its textarea", () => {
  const footer = readFileSync(join(srcRoot, "components", "Footer.tsx"), "utf8");
  assert.match(footer, /<NativeDialog\b/, "Footer must render NativeDialog");
  assert.match(footer, /aria-label="Close privacy dialog"/, "Footer close button must have aria-label");

  const playground = readFileSync(join(srcRoot, "app", "benchmark", "playground.tsx"), "utf8");
  assert.match(playground, /<label\s+htmlFor="benchmark-json-input"/, "BenchmarkPlayground must render label for textarea");
  assert.match(playground, /id="benchmark-json-input"/, "BenchmarkPlayground textarea must define id='benchmark-json-input'");
});
