import { describe, expect, it } from "vitest";
import { formatShortcut, scoreFuzzy } from "./fuzzy";

describe("scoreFuzzy", () => {
  it("ranks exact > prefix > word-boundary > substring > subsequence", () => {
    const exact = scoreFuzzy("review", "Review");
    const prefix = scoreFuzzy("rev", "Review queue");
    const wordBoundary = scoreFuzzy("queue", "Review queue");
    const substring = scoreFuzzy("iew", "Review queue");
    const subsequence = scoreFuzzy("rvq", "Review queue");

    expect(exact).toBeGreaterThan(prefix);
    expect(prefix).toBeGreaterThan(wordBoundary);
    expect(wordBoundary).toBeGreaterThan(substring);
    expect(substring).toBeGreaterThan(subsequence);
    expect(subsequence).toBeGreaterThan(0);
  });

  it("matches multi-token queries across label and secondary metadata", () => {
    const score = scoreFuzzy(
      "orch dag",
      "Open orchestration DAG & timeline",
      "workflow graph stages",
    );
    expect(score).toBeGreaterThan(300);
    expect(scoreFuzzy("orch zzz", "Open orchestration DAG & timeline")).toBe(-1);
  });

  it("returns -1 when characters do not match", () => {
    expect(scoreFuzzy("xyz", "Orchestration")).toBe(-1);
  });
});

describe("formatShortcut", () => {
  it("returns undefined when no shortcut is given", () => {
    expect(formatShortcut(undefined, "mod")).toBeUndefined();
  });

  it("formats single-key modified shortcuts", () => {
    const formatted = formatShortcut("k", "mod");
    expect(formatted).toMatch(/^(⌘K|Ctrl\+K)$/);

    const shifted = formatShortcut("r", "mod+shift");
    expect(shifted).toMatch(/^(⇧⌘R|Shift\+Ctrl\+R)$/);
  });
});
