/** A run of command output: plain text or a `path:line[:col]` reference. */
export type OutputPart = { text: string } | { text: string; path: string; line: number };

const FILE_REF = /((?:[A-Za-z]:)?[\w.@\-/\\]*[\w@\-]\.[A-Za-z][A-Za-z0-9]{0,7}):(\d+)(?::(\d+))?/g;

/** Split an output line into text and file references (URLs are left alone). */
export function splitFileRefs(line: string): OutputPart[] {
  // Very long lines (minified bundles, base64) are shown as-is: scanning them
  // costs far more than any link is worth.
  if (line.length > 2000) return [{ text: line }];
  const parts: OutputPart[] = [];
  let last = 0;
  for (const m of line.matchAll(FILE_REF)) {
    const start = m.index ?? 0;
    const tokenStart = Math.max(line.lastIndexOf(" ", start), line.lastIndexOf("\t", start)) + 1;
    if (line.slice(tokenStart, start + m[0].length).includes("://")) continue; // host:port inside a URL
    if (start > last) parts.push({ text: line.slice(last, start) });
    parts.push({ text: m[0], path: m[1], line: Number(m[2]) });
    last = start + m[0].length;
  }
  if (last < line.length) parts.push({ text: line.slice(last) });
  return parts;
}
