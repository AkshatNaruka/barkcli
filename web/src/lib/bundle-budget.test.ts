// @ts-nocheck
import fs from "node:fs";
import path from "node:path";
import zlib from "node:zlib";
import { describe, expect, it } from "vitest";

const WEB_ROOT = path.resolve(__dirname, "../..");
const SRC_ROOT = path.join(WEB_ROOT, "src");
const DIST_INDEX_JS = path.join(WEB_ROOT, "dist/assets/index.js");
const DIST_INDEX_HTML = path.join(WEB_ROOT, "dist/index.html");
const MAX_INDEX_GZIP_BYTES = 200 * 1024;

function readSrc(relPath: string): string {
  return fs.readFileSync(path.join(SRC_ROOT, relPath), "utf8");
}

function staticImportSpecifiers(source: string): string[] {
  const matches: string[] = [];
  const re = /^\s*import\s+(?!type\b)[\s\S]*?\bfrom\s+["']([^"']+)["']/gm;
  let m: RegExpExecArray | null;
  while ((m = re.exec(source)) !== null) {
    matches.push(m[1]);
  }
  return matches;
}

describe("entry bundle code-splitting guardrails", () => {
  it("keeps heavy libraries and demo.ts out of entry static imports", () => {
    const mainImports = staticImportSpecifiers(readSrc("main.tsx"));
    expect(mainImports).not.toContain("./lib/demo");
    expect(mainImports).toContain("./lib/demoMode");
    expect(readSrc("main.tsx")).toContain('import "@xyflow/react/dist/style.css"');

    const appImports = staticImportSpecifiers(readSrc("App.tsx"));
    for (const forbidden of [
      "./lib/demo",
      "./shell/ProjectsDashboard",
      "./shell/ProjectHub",
      "./shell/ThreadsShell",
      "./shell/BrainSurface",
      "./shell/AgentsSurface",
      "./components/BoardView",
      "./components/TableView",
      "./components/ListView",
      "./components/SpecsView",
      "./components/CardForm",
      "./components/CommandPalette",
      "./components/QuickOpen",
      "./components/CommandRunner",
      "./components/GlobalSettingsModal",
      "./components/GlobalUsageModal",
      "./components/GlobalDocsModal",
    ]) {
      expect(appImports, `App.tsx should lazy-load ${forbidden}`).not.toContain(forbidden);
    }

    const apiImports = staticImportSpecifiers(readSrc("lib/api.ts"));
    expect(apiImports).not.toContain("js-yaml");
    expect(apiImports).not.toContain("./demo");

    const agentsImports = staticImportSpecifiers(readSrc("shell/AgentsSurface.tsx"));
    expect(agentsImports).not.toContain("../components/OrchestraWorkView");

    for (const mdConsumer of [
      "threads/ThreadPane.tsx",
      "components/DocsView.tsx",
      "components/QuickOpen.tsx",
    ]) {
      const imports = staticImportSpecifiers(readSrc(mdConsumer));
      expect(imports, `${mdConsumer} should use LazyMarkdown instead of react-markdown`).not.toContain("react-markdown");
      expect(imports, `${mdConsumer} should use LazyMarkdown instead of rehype-highlight`).not.toContain("rehype-highlight");
    }
  });

  it("keeps built dist/assets/index.js <= 200 kB gzipped and free of lazy-loaded libraries", () => {
    if (!fs.existsSync(DIST_INDEX_JS)) {
      // Allow running unit tests before `npm run build` on a fresh checkout;
      // after `npm run build` this verifies the real Rollup output.
      return;
    }

    const raw = fs.readFileSync(DIST_INDEX_JS);
    const gzipBytes = zlib.gzipSync(raw, { level: 9 }).length;
    expect(gzipBytes).toBeLessThanOrEqual(MAX_INDEX_GZIP_BYTES);

    const content = raw.toString("utf8");
    // Ensure none of the heavy lazy-loaded libraries or demo store were pulled into index.js.
    const forbiddenSignatures: Array<[string, RegExp]> = [
      ["recharts", /recharts-wrapper|ResponsiveContainer/],
      ["@xyflow/react", /react-flow__renderer|react-flow__viewport/],
      ["@dagrejs/dagre", /acyclicer|network-simplex/],
      ["@dnd-kit/core", /DndContext|DraggableOverlay|closestCorners/],
      ["highlight.js", /hljs-keyword|highlightAuto|registerLanguage/],
      ["js-yaml", /YAMLException|DEFAULT_SCHEMA|cannot read a block mapping entry/],
      ["web/src/lib/demo.ts", /cp-seed-1|before-bundle-prune|seedDemoThreads/],
    ];

    for (const [label, pattern] of forbiddenSignatures) {
      expect(
        pattern.test(content),
        `dist/assets/index.js must not contain ${label}`
      ).toBe(false);
    }

    // Preserve exact entry filename for desktop verify-app.sh and smoke-app.sh.
    if (fs.existsSync(DIST_INDEX_HTML)) {
      const html = fs.readFileSync(DIST_INDEX_HTML, "utf8");
      expect(html).toContain("assets/index.js");
      expect(html).not.toContain("vendor-charts.js");
      expect(html).not.toContain("vendor-flow.js");
      expect(html).not.toContain("vendor-dnd.js");
      expect(html).not.toContain("vendor-markdown.js");
      expect(html).not.toContain("vendor-yaml.js");
      expect(html).not.toContain("vendor-3d.js");
    }
  });
});
