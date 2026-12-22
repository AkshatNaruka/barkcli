// Label color system — auto-assign from a 10-color palette by name hash.
// Colors come from CSS vars (--label-0 .. --label-9) so they adapt to theme.

import { LABEL_PALETTES } from "./theme";

export const LABEL_COLORS = LABEL_PALETTES.dark;
export const LABEL_BG_TINT_PERCENT = 14;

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

export function labelColor(name: string): LabelStyle {
  const idx = hashString(name.toLowerCase()) % LABEL_COLORS.length;
  const color = `var(--label-${idx})`;
  return {
    color,
    bg: `color-mix(in srgb, ${color} ${LABEL_BG_TINT_PERCENT}%, transparent)`,
    className: "",
  };
}

/** Tailwind-friendly class string using arbitrary values with CSS vars */
export function labelClasses(name: string): string {
  const idx = hashString(name.toLowerCase()) % LABEL_COLORS.length;
  return `text-[var(--label-${idx})] bg-[color-mix(in_srgb,var(--label-${idx})_${LABEL_BG_TINT_PERCENT}%,transparent)]`;
}
