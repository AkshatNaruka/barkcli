/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";
import { LABEL_PALETTES, PALETTES } from "./theme";
import { LABEL_BG_TINT_PERCENT, LABEL_COLORS, labelColor } from "./labels";

const ALL_SOURCE_FILES = import.meta.glob<string>("../**/*.{ts,tsx}", {
  query: "?raw",
  import: "default",
  eager: true,
});

function parseHex(hex: string): [number, number, number] {
  const clean = hex.trim().replace(/^#/, "");
  if (clean.length !== 6) {
    throw new Error(`Expected 6-digit hex color, got "${hex}"`);
  }
  return [
    parseInt(clean.slice(0, 2), 16),
    parseInt(clean.slice(2, 4), 16),
    parseInt(clean.slice(4, 6), 16),
  ];
}

function srgbChannelToLinear(channel: number): number {
  const s = channel / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

/** WCAG 2.2 relative luminance (Technique G18). */
export function relativeLuminance(hex: string): number {
  const [r, g, b] = parseHex(hex);
  return (
    0.2126 * srgbChannelToLinear(r) +
    0.7152 * srgbChannelToLinear(g) +
    0.0722 * srgbChannelToLinear(b)
  );
}

/** WCAG 2.2 contrast ratio between two opaque sRGB hex colors. */
export function contrastRatio(fgHex: string, bgHex: string): number {
  const l1 = relativeLuminance(fgHex);
  const l2 = relativeLuminance(bgHex);
  const lighter = Math.max(l1, l2);
  const darker = Math.min(l1, l2);
  return (lighter + 0.05) / (darker + 0.05);
}

/** Alpha-composite a foreground hex color at `alpha` (0..1) over an opaque background hex color in sRGB. */
export function blendOver(fgHex: string, alpha: number, bgHex: string): string {
  const [fr, fg, fb] = parseHex(fgHex);
  const [br, bg, bb] = parseHex(bgHex);
  const mix = (f: number, b: number) => Math.round(f * alpha + b * (1 - alpha));
  return `#${[mix(fr, br), mix(fg, bg), mix(fb, bb)]
    .map((c) => c.toString(16).padStart(2, "0"))
    .join("")}`;
}

const MUTED_OPACITY_REGEX = new RegExp(`\\b(?:[a-z0-9-]+:)*text-muted\\/[0-9a-zA-Z.\\[\\]]+`, "g");

export function findMutedOpacityUsages(
  source: string,
  relPath: string
): Array<{ file: string; line: number; match: string }> {
  const findings: Array<{ file: string; line: number; match: string }> = [];
  const lines = source.split("\n");
  for (let i = 0; i < lines.length; i++) {
    const matches = lines[i].match(MUTED_OPACITY_REGEX);
    if (!matches) continue;
    for (const match of matches) {
      findings.push({ file: relPath, line: i + 1, match });
    }
  }
  return findings;
}

describe("WCAG 2.2 SC 1.4.3 contrast tokens", () => {
  const MIN_NORMAL_TEXT_CONTRAST = 4.5;
  const SURFACES = ["bg", "surface", "card", "cardHover"] as const;
  const TEXT_TOKENS = ["text", "mutedStrong", "muted", "mutedSubtle"] as const;

  it("ensures --text, --muted-strong, --muted, and --muted-subtle meet >= 4.5:1 across all five themes", () => {
    const failures: string[] = [];

    for (const [themeName, palette] of Object.entries(PALETTES)) {
      for (const token of TEXT_TOKENS) {
        const fg = palette[token];
        for (const surface of SURFACES) {
          const bg = palette[surface];
          const ratio = contrastRatio(fg, bg);
          if (ratio < MIN_NORMAL_TEXT_CONTRAST) {
            failures.push(
              `${themeName}.${token} (${fg}) on ${surface} (${bg}) = ${ratio.toFixed(2)}:1 (< ${MIN_NORMAL_TEXT_CONTRAST}:1)`
            );
          }
        }
      }
    }

    expect(failures, failures.join("\n")).toEqual([]);
  });

  it("ensures all 10 LabelChip slots (--label-0 .. --label-9) meet >= 4.5:1 over their tinted backgrounds in dark and light modes", () => {
    const failures: string[] = [];
    const tintAlpha = LABEL_BG_TINT_PERCENT / 100;

    const darkSurfaces = (["graphite", "black", "slate", "neon"] as const).flatMap((themeName) =>
      SURFACES.map((surface) => ({
        label: `${themeName}.${surface}`,
        hex: PALETTES[themeName][surface],
      }))
    );
    const lightSurfaces = SURFACES.map((surface) => ({
      label: `light.${surface}`,
      hex: PALETTES.light[surface],
    }));

    expect(LABEL_PALETTES.dark).toHaveLength(10);
    expect(LABEL_PALETTES.light).toHaveLength(10);
    expect(LABEL_COLORS).toHaveLength(10);

    for (let slot = 0; slot < LABEL_PALETTES.dark.length; slot++) {
      const fg = LABEL_PALETTES.dark[slot];
      for (const surface of darkSurfaces) {
        const tintedBg = blendOver(fg, tintAlpha, surface.hex);
        const ratio = contrastRatio(fg, tintedBg);
        if (ratio < MIN_NORMAL_TEXT_CONTRAST) {
          failures.push(
            `dark --label-${slot} (${fg}) over ${LABEL_BG_TINT_PERCENT}% tint on ${surface.label} (${tintedBg}) = ${ratio.toFixed(2)}:1`
          );
        }
      }
    }

    for (let slot = 0; slot < LABEL_PALETTES.light.length; slot++) {
      const fg = LABEL_PALETTES.light[slot];
      for (const surface of lightSurfaces) {
        const tintedBg = blendOver(fg, tintAlpha, surface.hex);
        const ratio = contrastRatio(fg, tintedBg);
        if (ratio < MIN_NORMAL_TEXT_CONTRAST) {
          failures.push(
            `light --label-${slot} (${fg}) over ${LABEL_BG_TINT_PERCENT}% tint on ${surface.label} (${tintedBg}) = ${ratio.toFixed(2)}:1`
          );
        }
      }
    }

    expect(failures, failures.join("\n")).toEqual([]);
  });

  it("keeps labelColor() wired to theme-aware CSS custom properties", () => {
    const style = labelColor("reports");
    expect(style.color).toMatch(/^var\(--label-[0-9]\)$/);
    expect(style.bg).toContain(style.color);
    expect(style.bg).toContain(`${LABEL_BG_TINT_PERCENT}%`);
  });

  it("exports contrast-verified graphite and light palettes with distinct muted tiers", () => {
    for (const [themeName, palette] of Object.entries(PALETTES)) {
      const subtleLum = relativeLuminance(palette.mutedSubtle);
      const mutedLum = relativeLuminance(palette.muted);
      const strongLum = relativeLuminance(palette.mutedStrong);
      const textLum = relativeLuminance(palette.text);
      if (themeName === "light") {
        expect(subtleLum).toBeGreaterThan(mutedLum);
        expect(mutedLum).toBeGreaterThan(strongLum);
        expect(strongLum).toBeGreaterThan(textLum);
      } else {
        expect(subtleLum).toBeLessThan(mutedLum);
        expect(mutedLum).toBeLessThan(strongLum);
        expect(strongLum).toBeLessThan(textLum);
      }
    }
  });
});

describe("Static contrast guardrail: disallow muted opacity utility modifiers", () => {
  it("flags opacity modifiers on text-muted", () => {
    const sample = `<span className="${["text-muted", "60"].join("/")}">meta</span>`;
    const findings = findMutedOpacityUsages(sample, "components/Sample.tsx");
    expect(findings).toHaveLength(1);
    expect(findings[0].match).toBe(["text-muted", "60"].join("/"));

    const placeholderSample = `<input className="placeholder:${["text-muted", "50"].join("/")}" />`;
    expect(findMutedOpacityUsages(placeholderSample, "components/Sample.tsx")).toHaveLength(1);
  });

  it("has zero muted opacity modifier usages across web/src/", () => {
    const entries = Object.entries(ALL_SOURCE_FILES);
    expect(entries.length).toBeGreaterThan(30);

    const violations = entries.flatMap(([filePath, source]) => {
      const rel = filePath.replace(/^\.\.\//, "");
      return findMutedOpacityUsages(source, rel);
    });

    expect(
      violations,
      violations.map((v) => `${v.file}:${v.line} uses disallowed ${v.match}`).join("\n")
    ).toEqual([]);
  });
});
