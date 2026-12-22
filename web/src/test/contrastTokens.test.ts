/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import { LABEL_PALETTES, PALETTES } from "../lib/theme";
import { LABEL_BG_TINT_PERCENT, LABEL_COLORS, labelClasses, labelColor } from "../lib/labels";

const SOURCE_FILES = import.meta.glob<string>("../**/*.{ts,tsx}", {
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

type Rgb = [number, number, number];

function hexToRgb(hex: string): Rgb {
  const clean = hex.replace("#", "");
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function relativeLuminance([r, g, b]: Rgb): number {
  const linear = [r, g, b].map((channel) => {
    const s = channel / 255;
    return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
}

function contrastRatio(fg: string | Rgb, bg: string | Rgb): number {
  const l1 = relativeLuminance(typeof fg === "string" ? hexToRgb(fg) : fg);
  const l2 = relativeLuminance(typeof bg === "string" ? hexToRgb(bg) : bg);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

function compositeOver(fgHex: string, alpha: number, bgHex: string): Rgb {
  const [fr, fg, fb] = hexToRgb(fgHex);
  const [br, bg, bb] = hexToRgb(bgHex);
  return [
    fr * alpha + br * (1 - alpha),
    fg * alpha + bg * (1 - alpha),
    fb * alpha + bb * (1 - alpha),
  ];
}

const MUTED_OPACITY_RE = /\b(?:[a-z-]+:)*text-muted\/(?:\d+|\[[^\]]+\])/;

export interface MutedOpacityViolation {
  file: string;
  line: number;
  snippet: string;
}

export function findMutedOpacityUsages(
  source: string,
  file: string
): MutedOpacityViolation[] {
  const lines = source.split(/\r?\n/);
  const violations: MutedOpacityViolation[] = [];
  for (let i = 0; i < lines.length; i++) {
    if (MUTED_OPACITY_RE.test(lines[i])) {
      violations.push({
        file,
        line: i + 1,
        snippet: lines[i].trim(),
      });
    }
  }
  return violations;
}

describe("WCAG 2.2 SC 1.4.3 color contrast tokens", () => {
  it("keeps --muted-subtle, --muted, --muted-strong, and --text >= 4.5:1 against all surfaces in all 5 themes", () => {
    const surfaceKeys = ["bg", "surface", "card", "cardHover"] as const;
    const textKeys = ["mutedSubtle", "muted", "mutedStrong", "text"] as const;

    for (const [themeName, palette] of Object.entries(PALETTES)) {
      for (const textKey of textKeys) {
        const fg = palette[textKey];
        for (const surfaceKey of surfaceKeys) {
          const bg = palette[surfaceKey];
          const ratio = contrastRatio(fg, bg);
          expect(
            ratio,
            `${themeName}: ${textKey} (${fg}) vs ${surfaceKey} (${bg}) = ${ratio.toFixed(2)}:1`
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });

  it("keeps all 10 --label-0..--label-9 slots >= 4.5:1 over their tinted backgrounds in dark and light themes", () => {
    const tintAlpha = LABEL_BG_TINT_PERCENT / 100;
    const darkThemes = ["graphite", "black", "slate", "neon"] as const;
    const surfaceKeys = ["bg", "surface", "card", "cardHover"] as const;

    expect(LABEL_PALETTES.dark).toHaveLength(10);
    expect(LABEL_PALETTES.light).toHaveLength(10);
    expect(LABEL_COLORS).toHaveLength(10);

    LABEL_PALETTES.dark.forEach((fg, idx) => {
      for (const themeName of darkThemes) {
        const palette = PALETTES[themeName];
        for (const surfaceKey of surfaceKeys) {
          const chipBg = compositeOver(fg, tintAlpha, palette[surfaceKey]);
          const ratio = contrastRatio(fg, chipBg);
          expect(
            ratio,
            `dark(${themeName}) --label-${idx} (${fg}) over ${LABEL_BG_TINT_PERCENT}% tint on ${surfaceKey} (${palette[surfaceKey]}) = ${ratio.toFixed(2)}:1`
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    });

    LABEL_PALETTES.light.forEach((fg, idx) => {
      const palette = PALETTES.light;
      for (const surfaceKey of surfaceKeys) {
        const chipBg = compositeOver(fg, tintAlpha, palette[surfaceKey]);
        const ratio = contrastRatio(fg, chipBg);
        expect(
          ratio,
          `light --label-${idx} (${fg}) over ${LABEL_BG_TINT_PERCENT}% tint on ${surfaceKey} (${palette[surfaceKey]}) = ${ratio.toFixed(2)}:1`
        ).toBeGreaterThanOrEqual(4.5);
      }
    });
  });

  it("returns CSS variable tokens from labelColor and labelClasses", () => {
    const style = labelColor("reports");
    expect(style.color).toMatch(/^var\(--label-[0-9]\)$/);
    expect(style.bg).toBe(`color-mix(in srgb, ${style.color} ${LABEL_BG_TINT_PERCENT}%, transparent)`);

    const classes = labelClasses("reports");
    expect(classes).toContain(`text-[${style.color}]`);
    expect(classes).toContain(`${LABEL_BG_TINT_PERCENT}%`);
  });

  it("keeps index.css root tokens in sync with PALETTES.graphite and LABEL_PALETTES.dark", async () => {
    const css = await readIndexCss();
    expect(css).toContain(`--muted-subtle: ${PALETTES.graphite.mutedSubtle};`);
    expect(css).toContain(`--muted: ${PALETTES.graphite.muted};`);
    expect(css).toContain(`--muted-strong: ${PALETTES.graphite.mutedStrong};`);
    LABEL_PALETTES.dark.forEach((hex, idx) => {
      expect(css).toContain(`--label-${idx}: ${hex};`);
    });
  });

  it("has zero text-muted/<opacity> utility usages across web/src/", () => {
    const entries = Object.entries(SOURCE_FILES).filter(
      ([filePath]) => !filePath.includes(".test.")
    );
    expect(entries.length).toBeGreaterThan(20);

    const violations = entries.flatMap(([filePath, content]) =>
      findMutedOpacityUsages(content, filePath.replace(/^\.\.\//, ""))
    );

    expect(
      violations,
      violations.map((v) => `${v.file}:${v.line}: ${v.snippet}`).join("\n")
    ).toEqual([]);
  });

  it("flags regressions when a text-muted/<opacity> utility is introduced", () => {
    const sample = `
      <span className="text-muted/60">Dimmed</span>
      <input className="placeholder:text-muted/50" />
      <span className="text-muted-subtle">Safe</span>
    `;
    const violations = findMutedOpacityUsages(sample, "Example.tsx");
    expect(violations).toHaveLength(2);
    expect(violations.map((v) => v.line)).toEqual([2, 3]);
  });
});
