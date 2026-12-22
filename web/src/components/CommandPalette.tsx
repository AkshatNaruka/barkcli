import React, { useEffect, useMemo, useRef, useState } from "react";
import type { Board as BoardType, Card, ThreadSummary } from "../lib/types";
import { THEMES, useTheme } from "../lib/theme.tsx";
import { navigate, updateRouteState } from "../lib/hashnav";
import { SURFACES } from "../lib/surfaces";
import { APP_COMMANDS, PROJECT_TOOLS, openProjectTool } from "../lib/commands";
import { AccessibleDialog } from "./AccessibleDialog";
import { fetchThreads } from "../lib/api";
import { relativeTime, threadStatus } from "../lib/threads";
import { formatShortcut, scoreFuzzy } from "../lib/fuzzy";

interface Props {
  board?: BoardType | null;
  boardName?: string | null;
  onClose: () => void;
  onNavigate: (colId: string, cardId: string) => void;
  onAddCard: (colId: string) => void;
  onEditCard: (card: Card) => void;
  onCustomize: () => void;
  onCommand?: (id: string) => void;
  onQuickOpen?: () => void;
  onCommandRunner?: () => void;
  onOpenProject?: () => void;
}

interface Row {
  key: string;
  /** Used for ordering only; rows are rendered as one flat list. */
  section: string;
  label: string;
  description?: string;
  /** Extra searchable text that is not shown in the row. */
  keywords?: string;
  /** Optional visible keyboard shortcut hint (e.g. ⌘K, ⇧⌘R). */
  shortcut?: string;
  /** Optional status tone for active runs/threads. */
  badge?: { label: string; tone: "accent" | "warning" | "success" | "danger" };
  /** Tie-breaker boost for high-signal active runs/operator actions. */
  boost?: number;
  run: () => void;
}

const SECTION_ORDER = ["Threads", "Operator", "Commands", "Tools", "Go to", "Cards", "Appearance"];

function rank(row: Row, query: string): number {
  const score = scoreFuzzy(query, row.label, `${row.description || ""} ${row.keywords || ""}`);
  if (score < 0) return -1;
  return score + (row.boost || 0);
}

function pick(rows: Row[], query: string, limit: number): Row[] {
  if (!query) return rows.slice(0, limit);
  return rows
    .map((row) => ({ row, score: rank(row, query) }))
    .filter((item) => item.score >= 0)
    .sort((left, right) => right.score - left.score)
    .slice(0, limit)
    .map((item) => item.row);
}

function badgeToneClass(tone: NonNullable<Row["badge"]>["tone"]): string {
  switch (tone) {
    case "accent":
      return "border-accent/35 bg-accent-soft text-accent-text";
    case "warning":
      return "border-warning/35 bg-warning-soft text-warning";
    case "success":
      return "border-success/35 bg-success-soft text-success";
    case "danger":
      return "border-danger/35 bg-danger-soft text-danger";
  }
}

export function CommandPalette({
  board,
  boardName,
  onClose,
  onAddCard,
  onEditCard,
  onCustomize,
  onCommand,
  onQuickOpen,
  onCommandRunner,
  onOpenProject,
}: Props) {
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [threads, setThreads] = useState<ThreadSummary[]>([]);
  const listRef = useRef<HTMLDivElement>(null);
  const { setTheme } = useTheme();

  // Threads are the first thing the palette is for, so they load with it and
  // stay in step with the sidebar.
  useEffect(() => {
    let cancelled = false;
    const load = () => {
      fetchThreads(boardName || undefined)
        .then((next) => { if (!cancelled) setThreads(next); })
        .catch(() => {});
    };
    load();
    window.addEventListener("bark-threads-changed", load);
    return () => {
      cancelled = true;
      window.removeEventListener("bark-threads-changed", load);
    };
  }, [boardName]);

  const rows = useMemo(() => {
    const q = query.trim().toLowerCase();
    const close = (action: () => void) => () => { onClose(); action(); };

    const activeThreads = threads.filter((thread) => thread.status_group === "running");

    const threadRows: Row[] = [...threads]
      .sort((a, b) => Number(b.status_group === "running") - Number(a.status_group === "running"))
      .map((thread) => {
        const status = threadStatus(thread);
        const description = [
          thread.project_name,
          status.label,
          relativeTime(thread.last_seen || thread.updated_at),
        ].filter(Boolean).join(" · ");
        const isRunning = thread.status_group === "running";
        const isNeedsAttention = thread.status_group === "needs_you";
        return {
          key: `thread:${thread.id}`,
          section: "Threads",
          label: thread.title || thread.id,
          description,
          keywords: `${thread.id} ${thread.backend || ""} ${thread.column} ${thread.status_group} active run`,
          badge: isRunning
            ? { label: "live", tone: "accent" }
            : isNeedsAttention
              ? { label: "needs you", tone: "warning" }
              : undefined,
          boost: isRunning ? 35 : isNeedsAttention ? 20 : 0,
          run: close(() => navigate("chat", { thread: thread.id })),
        };
      });

    const operatorRows: Row[] = [
      {
        key: "op:active-runs",
        section: "Operator",
        label: "Jump to active runs",
        description:
          activeThreads.length > 0
            ? `${activeThreads.length} running now — inspect live orchestra`
            : "Open live agent runs and subagent pool",
        keywords: "active runs workers live orchestra pool agents",
        shortcut: formatShortcut("6", "mod"),
        badge:
          activeThreads.length > 0
            ? { label: `${activeThreads.length} active`, tone: "accent" }
            : undefined,
        boost: 25,
        run: close(() => {
          if (activeThreads.length === 1) {
            navigate("chat", { thread: activeThreads[0].id });
          } else {
            navigate("agents", { tool: "orchestra" });
          }
        }),
      },
      {
        key: "op:orchestration-dag",
        section: "Operator",
        label: "Open orchestration DAG & timeline",
        description: "Inspect multi-agent plan stages, dependencies, and execution timeline",
        keywords: "dag workflow graph timeline stages pipeline orchestra agents",
        boost: 20,
        run: close(() => navigate("agents", { tool: "orchestra" })),
      },
      {
        key: "op:inspect-receipts",
        section: "Operator",
        label: "Inspect receipts & evidence",
        description: "Verify deterministic gate proofs, diffs, and run receipts",
        keywords: "receipts evidence proof verification gate audit trust",
        boost: 15,
        run: close(() => {
          if (activeThreads[0]) {
            navigate("chat", { thread: activeThreads[0].id, panel: "evidence" });
          } else {
            updateRouteState({ panel: "evidence" });
            navigate("review");
          }
        }),
      },
      {
        key: "op:context-view",
        section: "Operator",
        label: "Open living project context",
        description: "Inspect project_context.md, memory, and architecture graph",
        keywords: "context memory brain project_context.md digest",
        shortcut: formatShortcut("7", "mod"),
        boost: 10,
        run: close(() => navigate("brain", { tool: "context" })),
      },
      {
        key: "op:review-queue",
        section: "Operator",
        label: "Open review & merge queue",
        description: "Review gate-passed diffs and approve merges",
        keywords: "review queue pr diff merge train gate",
        shortcut: formatShortcut("2", "mod"),
        boost: 10,
        run: close(() => navigate("review")),
      },
    ];

    const commandRows: Row[] = APP_COMMANDS
      // Opening the palette from inside the palette is a no-op.
      .filter((command) => command.id !== "command-palette" && onCommand)
      .map((command) => ({
        key: `command:${command.id}`,
        section: "Commands",
        label: command.label,
        description: command.hint,
        keywords: command.id,
        shortcut: formatShortcut(command.shortcut, command.modifiers),
        run: close(() => {
          if (command.id === "quick-open" && onQuickOpen) return onQuickOpen();
          if (command.id === "command-runner" && onCommandRunner) return onCommandRunner();
          if (command.id === "open-project" && onOpenProject) return onOpenProject();
          onCommand?.(command.id);
        }),
      }));

    const projectRow: Row = {
      key: "projects",
      section: "Commands",
      label: "All projects",
      description: "Switch to another project on this machine",
      keywords: "workspace switch",
      shortcut: formatShortcut("3", "mod"),
      run: close(() => navigate("projects")),
    };

    const surfaceLabels = new Set(SURFACES.map((surface) => surface.label.toLowerCase()));
    const toolRows: Row[] = PROJECT_TOOLS
      // Board, Review, History… already exist as surfaces; don't list them twice.
      .filter((tool) => !surfaceLabels.has(tool.label.toLowerCase()))
      .map((tool) => ({
        key: `tool:${tool.id}`,
        section: "Tools",
        label: tool.label,
        description: tool.hint,
        keywords: `${tool.id} ${tool.keywords || ""} ${tool.group}`,
        run: close(() => openProjectTool(tool)),
      }));

    // "All projects" above already covers the Projects destination with better
    // keywords, so it is not listed twice.
    const goRows: Row[] = SURFACES.filter((surface) => surface.id !== "projects").map((surface) => ({
      key: `go:${surface.id}`,
      section: "Go to",
      label: surface.label,
      description: surface.hint,
      keywords: `${surface.id} go to surface`,
      shortcut: surface.key ? formatShortcut(surface.key, "mod") : undefined,
      run: close(() => navigate(surface.id)),
    }));

    const columnName = (id: string) =>
      board?.columns.find((column) => column.id === id)?.name || id;
    const cardRows: Row[] = (board?.cards || []).map((card) => ({
      key: `card:${card.id}`,
      section: "Cards",
      label: card.title,
      description: `Card · ${columnName(card.column)}`,
      keywords: `${card.id} ${card.column} ${card.priority} ${(card.labels || []).join(" ")}`,
      run: close(() => onEditCard(card)),
    }));

    const appearanceRows: Row[] = [
      ...THEMES.map((theme) => ({
        key: `theme:${theme.id}`,
        section: "Appearance",
        label: `${theme.label} theme`,
        description: theme.hint,
        keywords: `theme ${theme.id} color`,
        run: close(() => setTheme(theme.id)),
      })),
      {
        key: "appearance",
        section: "Appearance",
        label: "Customize appearance",
        description: "Accent, layout, and sidebar density",
        keywords: "theme accent layout sidebar",
        run: close(onCustomize),
      },
    ];

    const newCardRows: Row[] = board
      ? [
          {
            key: "new-card",
            section: "Commands",
            label: "New card",
            description: `Add a card to ${board.columns[0]?.name || "the board"}`,
            keywords: "add task",
            run: close(() => onAddCard(board.columns[0]?.id || "todo")),
          },
          ...board.columns.map((column) => ({
            key: `add:${column.id}`,
            section: "Commands",
            label: `Add to ${column.name}`,
            description: "New card in this column",
            keywords: `new card ${column.id}`,
            run: close(() => onAddCard(column.id)),
          })),
        ]
      : [];

    if (!q) {
      // Nothing typed yet: recent threads, high-value operator actions, and top commands.
      return [
        ...pick(threadRows, "", 4),
        ...pick(operatorRows, "", 3),
        ...pick([...commandRows, projectRow, ...newCardRows], "", 6),
      ];
    }

    const candidates = [
      ...pick(threadRows, q, 6),
      ...pick(operatorRows, q, 5),
      ...pick([...commandRows, projectRow, ...newCardRows], q, 8),
      ...pick(toolRows, q, 6),
      ...pick(goRows, q, 6),
      ...pick(cardRows, q, 5),
      ...pick(appearanceRows, q, 4),
    ];

    return candidates
      .map((row) => ({ row, score: rank(row, q) }))
      .sort(
        (left, right) =>
          right.score - left.score ||
          SECTION_ORDER.indexOf(left.row.section) - SECTION_ORDER.indexOf(right.row.section),
      )
      .map((item) => item.row);
  }, [
    query,
    threads,
    board,
    onClose,
    onAddCard,
    onEditCard,
    onCustomize,
    onCommand,
    onQuickOpen,
    onCommandRunner,
    onOpenProject,
    setTheme,
  ]);

  useEffect(() => {
    setActive(0);
  }, [query]);

  useEffect(() => {
    setActive((current) => Math.min(current, Math.max(0, rows.length - 1)));
  }, [rows.length]);

  // Keep the keyboard cursor visible when the list is taller than the panel.
  useEffect(() => {
    const list = listRef.current;
    const row = list?.querySelector<HTMLElement>('[data-active="true"]');
    if (!list || !row) return;
    const listRect = list.getBoundingClientRect();
    const rowRect = row.getBoundingClientRect();
    if (rowRect.top < listRect.top) list.scrollTop -= listRect.top - rowRect.top + 6;
    else if (rowRect.bottom > listRect.bottom) list.scrollTop += rowRect.bottom - listRect.bottom + 6;
  }, [active, rows.length]);

  const onKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key === "ArrowDown") {
      event.preventDefault();
      setActive((current) => (rows.length ? (current + 1) % rows.length : 0));
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      setActive((current) => (rows.length ? (current - 1 + rows.length) % rows.length : 0));
      return;
    }
    if (event.key === "PageDown" && rows.length) {
      event.preventDefault();
      setActive((current) => Math.min(rows.length - 1, current + 5));
      return;
    }
    if (event.key === "PageUp" && rows.length) {
      event.preventDefault();
      setActive((current) => Math.max(0, current - 5));
      return;
    }
    if (event.key === "Home" && rows.length) {
      event.preventDefault();
      setActive(0);
      return;
    }
    if (event.key === "End" && rows.length) {
      event.preventDefault();
      setActive(rows.length - 1);
      return;
    }
    if (event.key === "Enter" && rows[active]) {
      event.preventDefault();
      rows[active].run();
    }
  };

  return (
    <AccessibleDialog label="Search or command" onClose={onClose} className="command-palette">
      <div className="flex min-h-0 flex-1 flex-col" onKeyDown={onKeyDown}>
        <div className="shrink-0 rounded-t-xl px-4 pb-2 pt-3.5 focus-within-ring">
          <input
            autoFocus
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search runs, threads, DAG, receipts, cards, or commands"
            aria-label="Search or command"
            role="combobox"
            aria-expanded="true"
            aria-controls="command-palette-list"
            aria-autocomplete="list"
            aria-activedescendant={rows[active] ? `command-palette-row-${active}` : undefined}
            className="w-full bg-transparent text-[15px] tracking-[-0.01em] text-text placeholder:text-muted"
          />
        </div>

        <div
          ref={listRef}
          id="command-palette-list"
          role="listbox"
          aria-label="Results"
          className="min-h-0 flex-1 overflow-y-auto px-2 pb-2"
        >
          {rows.length === 0 && (
            <div className="px-3 py-10 text-center">
              <p className="text-[13px] text-muted-strong">
                No matches{query.trim() ? ` for “${query.trim()}”` : ""}.
              </p>
              <p className="mt-1 text-[12px] text-muted">
                Try a thread title, “orchestra”, “receipts”, a card, or a command like “theme”.
              </p>
            </div>
          )}

          {rows.map((row, index) => (
            <div
              key={row.key}
              id={`command-palette-row-${index}`}
              role="option"
              aria-selected={index === active}
              data-active={index === active ? "true" : undefined}
              onMouseEnter={() => setActive(index)}
              onMouseDown={(event) => event.preventDefault()}
              onClick={row.run}
              className={`flex min-h-[36px] cursor-pointer items-center gap-3 rounded-lg px-3 py-2 transition-colors ${
                index === active ? "bg-white/[0.06]" : "hover:bg-white/[0.03]"
              }`}
            >
              <span className="min-w-0 shrink-0 truncate text-[13.5px] font-semibold leading-5 tracking-[-0.01em] text-text">
                {row.label}
              </span>
              {row.badge && (
                <span
                  className={`shrink-0 rounded border px-1.5 py-0.5 font-mono text-[10px] leading-none ${badgeToneClass(row.badge.tone)}`}
                >
                  {row.badge.label}
                </span>
              )}
              {row.description && (
                <span className="min-w-0 flex-1 truncate text-[13px] leading-5 text-muted">
                  {row.description}
                </span>
              )}
              {row.shortcut && (
                <kbd
                  className="ml-auto shrink-0 rounded border border-border bg-surface px-1.5 py-0.5 font-mono text-[10.5px] leading-none text-muted"
                  aria-label={`Shortcut ${row.shortcut}`}
                >
                  {row.shortcut}
                </kbd>
              )}
            </div>
          ))}
        </div>

        <div className="flex h-8 shrink-0 items-center justify-between border-t border-white/[0.04] px-4 text-[11px] text-muted">
          <span>↑↓ navigate · ↵ open · esc close</span>
          <span>
            {rows.length} {rows.length === 1 ? "result" : "results"}
          </span>
        </div>
      </div>
    </AccessibleDialog>
  );
}
