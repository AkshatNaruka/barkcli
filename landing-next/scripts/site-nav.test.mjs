// One navigation everywhere (launch Task 18): every top-level section's
// layout renders the homepage's SiteNav, and no page draws its own header.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const app = join(dirname(fileURLToPath(import.meta.url)), "..", "src", "app");
const SECTIONS = ["docs", "features", "benchmark", "compare", "guides", "integrations", "use-cases"];

function pages(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) pages(p, out);
    else if (/\.(tsx|ts)$/.test(name)) out.push(p);
  }
  return out;
}

test("every section layout renders SiteNav", () => {
  for (const section of SECTIONS) {
    const layout = join(app, section, "layout.tsx");
    assert.ok(existsSync(layout), `${section}/layout.tsx is missing`);
    assert.match(readFileSync(layout, "utf8"), /<SiteNav\s*\/>/, `${section}/layout.tsx must render <SiteNav />`);
  }
});

test("no section page draws its own navigation", () => {
  for (const section of SECTIONS) {
    for (const file of pages(join(app, section))) {
      const text = readFileSync(file, "utf8");
      assert.doesNotMatch(text, /DocsNav|NAV_LINKS/, `${file.slice(app.length + 1)} has its own navigation`);
    }
  }
});
