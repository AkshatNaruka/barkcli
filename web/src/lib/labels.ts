import { LABEL_PALETTES } from "./theme";

// Label color system — auto-assign from a 10-color palette by name hash.
// Colors come from CSS vars (--label-0 .. --label-9) so they adapt to theme.

export const LABEL_COLORS = [...LABEL_PALETTES.dark];
export const LABEL_BG_TINT_PERCENT = 13;

function hashString(s: string): number {
  let h = 0;
  for (let i = 0; i < s.length; i++) {
    h = (h * 31 + s.charCodeAt(i)) >>> 0;
  }
  return h;
}

export interface LabelStyle {
  color: string;
  bg: string;
  className: string;
}

export function labelColorIndex(name: string): number {
  return hashString(name.toLowerCase()) % LABEL_COLORS.length;
}

export function labelColor(name: string): LabelStyle {
  const idx = labelColorIndex(name);
  const color = `var(--label-${idx})`;
  return {
    color,
    bg: `color-mix(in srgb, ${color} ${LABEL_BG_TINT_PERCENT}%, transparent)`,
    className: labelClasses(name),
  };
}

/** Tailwind-friendly class string using arbitrary values with CSS vars */
export function labelClasses(name: string): string {
  const idx = labelColorIndex(name);
  return `text-[var(--label-${idx})] bg-[color-mix(in_srgb,var(--label-${idx})_${LABEL_BG_TINT_PERCENT}%,transparent)]`;
}
