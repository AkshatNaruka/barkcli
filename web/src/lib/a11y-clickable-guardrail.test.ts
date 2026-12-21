/// <reference types="vite/client" />
import { describe, expect, it } from "vitest";

const ALLOWLIST_COMMENT = /a11y-allow-click\s*:/;

/**
 * Approved pre-existing non-interactive containers (modal/overlay backdrops,
 * dialog stopPropagation wrappers, terminal focus-forwarding containers,
 * dropdown auto-close wrappers) and out-of-scope components tracked by
 * separate insights. New div/span onClick handlers MUST NOT be added here;
 * use a native <button>, <label>, InteractiveRow, ClosableTab, or an inline
 * `a11y-allow-click: <reason>` comment for non-interactive backdrops.
 */
const APPROVED_PREEXISTING: Array<{ file: string; match: RegExp }> = [
  // Modal/overlay backdrops and dialog stopPropagation wrappers
  { file: "App.tsx", match: /onClick=\{onClose\}/ },
  { file: "App.tsx", match: /onClick=\{\(e\)\s*=>\s*e\.stopPropagation\(\)\}/ },
  { file: "components/CalendarView.tsx", match: /onClick=\{\(\)\s*=>\s*setDayModal\(null\)\}/ },
  { file: "components/CalendarView.tsx", match: /onClick=\{\(e\)\s*=>\s*e\.stopPropagation\(\)\}/ },
  { file: "components/CardForm.tsx", match: /onClick=\{onCancel\}/ },
  { file: "components/CardForm.tsx", match: /onClick=\{\(e\)\s*=>\s*e\.stopPropagation\(\)\}/ },
  { file: "components/HistoryView.tsx", match: /fixed inset-0/ },
  { file: "components/HistoryView.tsx", match: /role="dialog"/ },
  { file: "components/KanbanCard.tsx", match: /fixed inset-0/ },
  { file: "components/KanbanCard.tsx", match: /onClick=\{\(e\)\s*=>\s*e\.stopPropagation\(\)\}/ },
  { file: "components/ReviewQueuePanel.tsx", match: /fixed inset-0/ },
  { file: "shell/ProjectsDashboard.tsx", match: /project-card-scrim/ },
  { file: "threads/ThreadPane.tsx", match: /fixed inset-0/ },
  // Dropdown menu auto-close wrappers
  { file: "threads/ThreadContextPopover.tsx", match: /onClick=\{\(\)\s*=>\s*setEditorMenuOpen\(false\)\}/ },
  { file: "threads/ThreadContextPopover.tsx", match: /onClick=\{\(\)\s*=>\s*setCommitMenuOpen\(false\)\}/ },
  // Terminal focus-forwarding containers & minimap scroll/preview containers
  { file: "shell/InspectorPane.tsx", match: /termInputRef\.current\?\.focus\(\)/ },
  { file: "shell/SurfacesPanel.tsx", match: /terminal-surface/ },
  { file: "threads/ThreadTerminalDrawer.tsx", match: /thread-terminal-drawer/ },
  { file: "threads/ThreadGutterTimeline.tsx", match: /group\/minimap/ },
  { file: "threads/ThreadGutterTimeline.tsx", match: /data-minimap-preview/ },
  // Existing ARIA-instrumented listbox option & out-of-scope components tracked separately
  { file: "components/CommandPalette.tsx", match: /role="option"/ },
  { file: "components/KanbanCard.tsx", match: /setShowDesc\(!showDesc\)/ },
  { file: "components/SkillsView.tsx", match: /role="button"/ },
  { file: "shell/InspectorPane.tsx", match: /role="tab"/ },
  { file: "threads/QueuedMessagesPanel.tsx", match: /role="button"/ },
];

const ALL_TSX_SOURCES = import.meta.glob<string>("../**/*.tsx", {
  query: "?raw",
  import: "default",
  eager: true,
});

/**
 * Extracts opening JSX tags for `<div>` and `<span>` while respecting braced
 * expressions (`{...}`) that may contain `=>` or nested braces.
 */
export function findUnapprovedClickableDivOrSpan(
  source: string,
  relPath: string
): Array<{ file: string; line: number; tag: string; snippet: string }> {
  const violations: Array<{ file: string; line: number; tag: string; snippet: string }> = [];
  const startRegex = /<(div|span)(?=[\s/>])/g;
  let match: RegExpExecArray | null;

  while ((match = startRegex.exec(source)) !== null) {
    const tag = match[1];
    const startIdx = match.index;
    let i = startIdx + match[0].length;
    let braceDepth = 0;
    let inString: '"' | "'" | "`" | null = null;

    while (i < source.length) {
      const ch = source[i];
      if (inString) {
        if (ch === "\\") {
          i += 2;
          continue;
        }
        if (ch === inString) inString = null;
      } else {
        if (ch === '"' || ch === "'" || ch === "`") {
          inString = ch;
        } else if (ch === "{") {
          braceDepth++;
        } else if (ch === "}") {
          braceDepth = Math.max(0, braceDepth - 1);
        } else if (ch === ">" && braceDepth === 0) {
          break;
        }
      }
      i++;
    }

    const openingTag = source.slice(startIdx, i + 1);
    if (!/\bonClick\s*=/.test(openingTag)) continue;

    const preceding = source.slice(Math.max(0, startIdx - 200), startIdx);
    const precedingLines = preceding.split("\n").slice(-2).join("\n");
    if (ALLOWLIST_COMMENT.test(precedingLines) || ALLOWLIST_COMMENT.test(openingTag)) {
      continue;
    }

    const normalizedPath = relPath.replace(/\\/g, "/");
    const approved = APPROVED_PREEXISTING.some(
      (entry) => entry.file === normalizedPath && entry.match.test(openingTag)
    );
    if (approved) continue;

    const line = source.slice(0, startIdx).split("\n").length;
    violations.push({
      file: normalizedPath,
      line,
      tag,
      snippet: openingTag.replace(/\s+/g, " ").slice(0, 140),
    });
  }

  return violations;
}

describe("Static a11y guardrail: no unapproved clickable div/span", () => {
  it("flags unapproved div/span onClick handlers unless an explicit a11y-allow-click comment is present", () => {
    const unapproved = findUnapprovedClickableDivOrSpan(
      `<div className="row" onClick={() => doThing()}>Click</div>`,
      "components/Example.tsx"
    );
    expect(unapproved).toHaveLength(1);
    expect(unapproved[0].tag).toBe("div");

    const unapprovedSpan = findUnapprovedClickableDivOrSpan(
      `<span onClick={handleNav}>Back</span>`,
      "components/Example.tsx"
    );
    expect(unapprovedSpan).toHaveLength(1);
    expect(unapprovedSpan[0].tag).toBe("span");

    const allowlisted = findUnapprovedClickableDivOrSpan(
      `{/* a11y-allow-click: modal backdrop */}\n<div className="fixed inset-0" onClick={onClose} />`,
      "components/Example.tsx"
    );
    expect(allowlisted).toHaveLength(0);
  });

  it("has zero unapproved div or span elements with onClick handlers in web/src/", () => {
    const entries = Object.entries(ALL_TSX_SOURCES).filter(
      ([filePath]) => !filePath.endsWith(".test.tsx")
    );
    expect(entries.length).toBeGreaterThan(20);

    const allViolations = entries.flatMap(([filePath, source]) => {
      const rel = filePath.replace(/^\.\.\//, "");
      return findUnapprovedClickableDivOrSpan(source, rel);
    });

    expect(
      allViolations,
      allViolations
        .map((v) => `${v.file}:${v.line} <${v.tag}> has unapproved onClick: ${v.snippet}`)
        .join("\n")
    ).toEqual([]);
  });
});
