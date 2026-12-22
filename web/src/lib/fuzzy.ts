/**
 * Fast fuzzy + multi-token ranked scorer for operator search surfaces
 * (CommandPalette, QuickOpen). Higher scores rank first; -1 means no match.
 */
export function scoreFuzzy(
  rawQuery: string,
  primary: string,
  secondary = "",
): number {
  const query = rawQuery.trim().toLowerCase();
  if (!query) return 0;

  const label = primary.toLowerCase();
  const extra = secondary.toLowerCase();
  const combined = extra ? `${label} ${extra}` : label;

  // 1. Exact label match
  if (label === query) return 1000;

  // 2. Label prefix match
  if (label.startsWith(query)) return 850 - Math.min(100, label.length - query.length);

  // 3. Word-boundary prefix match in label
  const words = label.split(/[\s/_:-]+/).filter(Boolean);
  if (words.some((w) => w.startsWith(query))) {
    return 720 - Math.min(80, label.length);
  }

  // 4. Contiguous substring match in label
  const labelIdx = label.indexOf(query);
  if (labelIdx !== -1) {
    return 620 - Math.min(80, labelIdx * 2);
  }

  // 5. Multi-token AND match across label + secondary metadata
  const tokens = query.split(/\s+/).filter(Boolean);
  if (tokens.length > 1) {
    let tokenScore = 0;
    for (const token of tokens) {
      if (label.includes(token)) {
        tokenScore += label.startsWith(token) ? 140 : 100;
      } else if (extra.includes(token)) {
        tokenScore += 55;
      } else {
        const sub = subsequenceScore(token, combined);
        if (sub < 0) return -1;
        tokenScore += Math.min(40, sub);
      }
    }
    return 320 + tokenScore;
  }

  // 6. Contiguous substring match in secondary description / keywords
  const extraIdx = extra.indexOf(query);
  if (extraIdx !== -1) {
    return 400 - Math.min(60, extraIdx);
  }

  // 7. Subsequence fuzzy match in label (preferred) then combined
  const labelSub = subsequenceScore(query, label);
  if (labelSub >= 0) return 200 + labelSub;

  const combinedSub = subsequenceScore(query, combined);
  if (combinedSub >= 0) return 80 + combinedSub;

  return -1;
}

function subsequenceScore(needle: string, haystack: string): number {
  let qi = 0;
  let score = 0;
  let consecutive = 0;
  let prevIndex = -2;

  for (let i = 0; i < haystack.length && qi < needle.length; i++) {
    if (haystack[i] === needle[qi]) {
      if (i === prevIndex + 1) {
        consecutive += 1;
        score += 12 + consecutive * 4;
      } else {
        consecutive = 0;
        score += 6;
      }
      // Bonus for matching at start of string or word boundary
      if (i === 0 || /[\s/_:-]/.test(haystack[i - 1])) {
        score += 14;
      }
      prevIndex = i;
      qi += 1;
    }
  }

  return qi === needle.length ? Math.min(180, score) : -1;
}

/**
 * Format a command shortcut + modifiers into compact visible keycaps.
 */
export function formatShortcut(shortcut?: string, modifiers?: string): string | undefined {
  if (!shortcut) return undefined;
  const isMac =
    typeof navigator !== "undefined" &&
    /mac|iphone|ipad|ipod/i.test(navigator.platform || navigator.userAgent || "");

  const mods = (modifiers || "").split("+").filter(Boolean);
  const parts: string[] = [];
  if (mods.includes("alt")) parts.push(isMac ? "⌥" : "Alt+");
  if (mods.includes("shift")) parts.push(isMac ? "⇧" : "Shift+");
  if (mods.includes("mod")) parts.push(isMac ? "⌘" : "Ctrl+");

  const key = shortcut.length === 1 ? shortcut.toUpperCase() : shortcut;
  return `${parts.join("")}${key}`;
}
