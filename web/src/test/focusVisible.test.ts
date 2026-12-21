/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import { ACCENT_IDS, accentColor } from "../lib/theme";

const TSX_SOURCES = import.meta.glob<string>("../**/*.tsx", {
  query: "?raw",
  import: "default",
  eager: true,
});

async function readIndexCss(): Promise<string> {
  const fsSpecifier = "node:fs";
  const pathSpecifier = "node:path";
  const processSpecifier = "node:process";
  const [fsMod, pathMod, procMod] = (await Promise.all([
    import(/* @vite-ignore */ fsSpecifier),
    import(/* @vite-ignore */ pathSpecifier),
    import(/* @vite-ignore */ processSpecifier),
  ])) as [
    { readFileSync(filePath: string, encoding: "utf8"): string },
    { resolve(...segments: string[]): string },
    { default: { cwd(): string } },
  ];
  return fsMod.readFileSync(
    pathMod.resolve(procMod.default.cwd(), "src/index.css"),
    "utf8"
  );
}

const OUTLINE_NONE_RE =
  /\b(?:(?:focus|focus-visible|focus-within|peer-focus|peer-focus-visible):)?outline-none\b/;

const PAIRED_FOCUS_INDICATOR_RE =
  /\b(?:focus|focus-visible|focus-within|peer-focus|peer-focus-visible):(?:ring(?:-[^\s"'`]+)?|border-[^\s"'`]+|bg-[^\s"'`]+|shadow(?:-[^\s"'`]+)?|outline-(?!none\b)[^\s"'`]+)\b|\bfocus(?:-within)?-ring(?:-inset)?\b/;

export interface UnpairedOutlineViolation {
  file: string;
  line: number;
  snippet: string;
}

export function findUnpairedOutlineNone(
  source: string,
  file: string
): UnpairedOutlineViolation[] {
  const lines = source.split(/\r?\n/);
  const violations: UnpairedOutlineViolation[] = [];

  for (let idx = 0; idx < lines.length; idx++) {
    const line = lines[idx];
    if (!OUTLINE_NONE_RE.test(line)) continue;

    let windowText = line;
    if (line.includes("className={`") && !line.includes("`}")) {
      windowText = lines.slice(idx, Math.min(lines.length, idx + 5)).join(" ");
    }

    if (!PAIRED_FOCUS_INDICATOR_RE.test(windowText)) {
      violations.push({
        file,
        line: idx + 1,
        snippet: line.trim(),
      });
    }
  }

  return violations;
}

function relativeLuminance(hex: string): number {
  const clean = hex.replace("#", "");
  const channels = [0, 2, 4].map((offset) => {
    const value = parseInt(clean.slice(offset, offset + 2), 16) / 255;
    return value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
}

function contrastRatio(hexA: string, hexB: string): number {
  const [lighter, darker] = [
    relativeLuminance(hexA),
    relativeLuminance(hexB),
  ].sort((a, b) => b - a);
  return (lighter + 0.05) / (darker + 0.05);
}

describe("Unified focus-visible layer and component hygiene", () => {
  it("does not suppress global input/textarea or summary focus outlines in index.css", async () => {
    const indexCss = await readIndexCss();
    expect(indexCss.length).toBeGreaterThan(1000);
    expect(indexCss).not.toMatch(/:focus-visible:not\(input\)/);
    expect(indexCss).not.toMatch(/:focus-visible:not\(textarea\)/);
    expect(indexCss).not.toMatch(
      /(?:^|\n)\s*(?:input|textarea):focus(?:-visible)?[\s\S]{0,120}?outline:\s*none/
    );
    expect(indexCss).not.toMatch(/\.thread-details\s*>\s*summary\s*\{[^}]*outline:\s*none/);
    expect(indexCss).not.toMatch(/\.thread-activity\s+summary\s*\{[^}]*outline:\s*none/);
  });

  it("defines shared two-color :focus-visible rules, .bark-field:focus-visible, and @layer utilities", async () => {
    const indexCss = await readIndexCss();
    expect(indexCss).toMatch(
      /:focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+var\(--accent\);[^}]*box-shadow:\s*0\s+0\s+0\s+2px\s+var\(--bg\);/
    );
    expect(indexCss).toMatch(
      /\.bark-field:focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+var\(--accent\);/
    );
    expect(indexCss).toMatch(/@layer\s+utilities\s*\{[\s\S]*\.focus-ring:focus-visible/);
    expect(indexCss).toMatch(/@layer\s+utilities\s*\{[\s\S]*\.focus-ring-inset:focus-visible/);
    expect(indexCss).toMatch(/@layer\s+utilities\s*\{[\s\S]*\.focus-within-ring:focus-within/);
    expect(indexCss).toMatch(
      /\.focus-within-ring\s+:is\(input,\s*textarea\):focus-visible\s*\{[^}]*outline:\s*2px\s+solid\s+transparent;/
    );
  });

  it("has zero unpaired outline-none utilities across web/src/**/*.tsx", () => {
    const entries = Object.entries(TSX_SOURCES);
    expect(entries.length).toBeGreaterThan(0);

    const allViolations: UnpairedOutlineViolation[] = [];
    for (const [filePath, content] of entries) {
      allViolations.push(...findUnpairedOutlineNone(content, filePath));
    }

    expect(allViolations).toEqual([]);
  });

  it("fails when an unpaired outline-none utility is introduced", () => {
    const sample = `
      export function BadControls() {
        return (
          <>
            <input className="w-full bg-transparent focus:outline-none" />
            <button className="px-2 py-1 outline-none">Click</button>
            <div className="peer-focus:outline-none rounded-full" />
            <input className="border focus:outline-none focus:ring-1 focus:ring-accent" />
          </>
        );
      }
    `;

    const violations = findUnpairedOutlineNone(sample, "BadControls.tsx");
    expect(violations).toHaveLength(3);
    expect(violations.map((v) => v.line)).toEqual([5, 6, 7]);
  });

  it("preserves >= 3:1 focus ring contrast across all 5 palettes and 8 accents", () => {
    const darkPalettes: Record<string, [string, string, string]> = {
      graphite: ["#080808", "#0d0d0d", "#141414"],
      black: ["#0a0908", "#100e0c", "#16130f"],
      slate: ["#0a0c10", "#101319", "#161a21"],
      neon: ["#060807", "#0b0f0c", "#111611"],
    };
    const lightSurfaces: [string, string, string] = ["#fbfaf8", "#f5f2ed", "#ffffff"];

    for (const [palette, surfaces] of Object.entries(darkPalettes)) {
      for (const accent of ACCENT_IDS) {
        const ringColor = accentColor(accent, "dark");
        for (const surface of surfaces) {
          expect(
            contrastRatio(ringColor, surface),
            `${palette}/${accent} (${ringColor}) vs ${surface}`
          ).toBeGreaterThanOrEqual(3.0);
        }
      }
    }

    for (const accent of ACCENT_IDS) {
      const ringColor = accentColor(accent, "light");
      for (const surface of lightSurfaces) {
        expect(
          contrastRatio(ringColor, surface),
          `light/${accent} (${ringColor}) vs ${surface}`
        ).toBeGreaterThanOrEqual(3.0);
      }
    }
  });
});
