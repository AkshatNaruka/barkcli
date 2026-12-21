import React, { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { DraggableAttributes } from "@dnd-kit/core";
import type { SyntheticListenerMap } from "@dnd-kit/core/dist/hooks/utilities";
import type { Card, Column } from "../lib/types";
import { Avatar } from "./Avatar";
import { PriorityBadge } from "./PriorityBadge";
import { Icon } from "./Icon";
import { LabelChip } from "./LabelChip";

interface Props {
  card: Card;
  columns?: Column[];
  isOverlay?: boolean;
  dragHandleRef?: (element: HTMLElement | null) => void;
  dragHandleAttributes?: DraggableAttributes;
  dragHandleListeners?: SyntheticListenerMap;
  onMoveCard?: (id: string, column: string) => void;
  onEdit: (card: Card) => void;
  onDelete: (id: string) => void;
  onTogglePin: (id: string) => void;
  onShowHistory: (cardId: string) => void;
  onShowActivity: (cardId: string) => void;
  onCopyCommitMsg: (card: Card) => void;
  onPlanCard: (card: Card) => void;
  onAskAgent: (card: Card) => void;
}

export const KanbanCard = React.memo(function KanbanCard({
  card,
  columns = [],
  isOverlay,
  dragHandleRef,
  dragHandleAttributes,
  dragHandleListeners,
  onMoveCard,
  onEdit,
  onDelete,
  onTogglePin,
  onShowHistory,
  onShowActivity,
  onCopyCommitMsg,
  onPlanCard,
  onAskAgent,
}: Props) {
  const [menuOpen, setMenuOpen] = useState(false);
  const [menuPos, setMenuPos] = useState<{ top: number; left: number }>({ top: 0, left: 0 });
  const [openFocusTarget, setOpenFocusTarget] = useState<"first" | "last">("first");
  const [showDesc, setShowDesc] = useState(false);
  const menuTriggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const menuId = useId();

  const otherColumns = useMemo(
    () => columns.filter((col) => col.id !== card.column),
    [columns, card.column]
  );

  const checklistDone = card.checklist.filter((i) => i.done).length;
  const checklistTotal = card.checklist.length;
  const checklistPct = checklistTotal > 0 ? Math.round((checklistDone / checklistTotal) * 100) : 0;
  const overdue = card.due_date && new Date(card.due_date) < new Date();
  const childCount = card.links.filter((l) => l.ty === "child").length;
  const blockedBy = card.blocked_by || card.links.find((l) => l.ty === "blocked-by")?.target;
  const stale =
    card.column !== "done" &&
    Date.now() - new Date(card.updated_at).getTime() > 7 * 24 * 3600 * 1000;

  const cardType = card.labels.find((l) => l.startsWith("type:"))?.replace("type:", "");
  const agentBackend =
    card.labels.find((l) => l.startsWith("agent:"))?.replace("agent:", "") ||
    (["opencode", "board", "codex", "claude"].includes(card.assignee?.toLowerCase() || "")
      ? card.assignee?.toLowerCase()
      : null);

  const displayLabels = card.labels
    .filter(
      (l) =>
        !l.startsWith("type:") &&
        !l.startsWith("agent:") &&
        !l.startsWith("sprint:")
    )
    .slice(0, 2);

  const closeMenu = (restoreFocus = false) => {
    setMenuOpen(false);
    if (restoreFocus) {
      menuTriggerRef.current?.focus();
    }
  };

  useLayoutEffect(() => {
    if (!menuOpen || !menuTriggerRef.current) return;
    const rect = menuTriggerRef.current.getBoundingClientRect();
    const width = 192;
    const measuredHeight = menuRef.current?.offsetHeight || 280 + (otherColumns.length > 0 ? 32 + otherColumns.length * 32 : 0);
    const openUp = rect.bottom + measuredHeight + 8 > window.innerHeight && rect.top - measuredHeight - 8 >= 8;
    const top = openUp
      ? Math.max(8, rect.top - measuredHeight - 6)
      : Math.min(rect.bottom + 6, Math.max(8, window.innerHeight - measuredHeight - 8));
    const left = Math.max(8, Math.min(rect.right - width, window.innerWidth - width - 8));
    setMenuPos((prev) => (prev.top === top && prev.left === left ? prev : { top, left }));
  }, [menuOpen, otherColumns.length]);

  useEffect(() => {
    if (!menuOpen) return;
    const items = menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]');
    if (items && items.length > 0) {
      const target = openFocusTarget === "last" ? items[items.length - 1] : items[0];
      target.focus();
    } else {
      menuRef.current?.focus();
    }

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target) || menuTriggerRef.current?.contains(target)) return;
      setMenuOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeMenu(true);
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [menuOpen, openFocusTarget]);

  const handleMenuKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(
      menuRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]') ?? []
    );
    if (!items.length) return;
    const currentIndex = items.findIndex((item) => item === document.activeElement);

    if (event.key === "ArrowDown") {
      event.preventDefault();
      const next = currentIndex >= 0 ? (currentIndex + 1) % items.length : 0;
      items[next].focus();
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      const prev = currentIndex >= 0 ? (currentIndex - 1 + items.length) % items.length : items.length - 1;
      items[prev].focus();
    } else if (event.key === "Home") {
      event.preventDefault();
      items[0].focus();
    } else if (event.key === "End") {
      event.preventDefault();
      items[items.length - 1].focus();
    } else if (event.key === "Tab") {
      setMenuOpen(false);
    }
  };

  return (
    <div
      className={`bg-card rounded-xl p-3.5 border transition-colors group relative ${
        blockedBy
          ? "border-danger/60 hover:border-danger"
          : "border-border hover:border-border-strong"
      } ${isOverlay ? "shadow-[var(--shadow)] rotate-1" : ""}`}
      style={{ contain: "layout style" }}
      onContextMenu={(e) => e.preventDefault()}
      onDoubleClick={() => onEdit(card)}
    >
      {/* Header: Title button + top-right action toolbar */}
      <div className="flex items-start justify-between gap-2">
        <button
          type="button"
          className="text-left font-medium text-sm text-text leading-snug cursor-pointer min-w-0 flex-1 bg-transparent border-0 p-0"
          aria-expanded={card.description ? showDesc : undefined}
          onClick={() => {
            if (card.description) setShowDesc((prev) => !prev);
          }}
          title={`${card.id}${card.description ? ` — ${card.description}` : ""}`}
        >
          {stale && <span className="inline-block w-1.5 h-1.5 rounded-full bg-warning mr-1.5" title="Stale — untouched for 7+ days" />}
          {card.pinned && <span className="text-warning/80 inline-block mr-1 -mt-px" title="Pinned"><Icon name="pin" size={11} /></span>}
          {card.title}
        </button>

        {/* Drag handle, Ask agent, and Card actions — visible on hover, focus-within, or while menu is open */}
        <div
          className={`flex items-center gap-0.5 shrink-0 -mr-1.5 -mt-1 transition-opacity ${
            menuOpen ? "opacity-100" : "opacity-0 group-hover:opacity-100 group-focus-within:opacity-100"
          }`}
        >
          <button
            ref={dragHandleRef}
            {...dragHandleAttributes}
            {...dragHandleListeners}
            type="button"
            aria-label={`Drag ${card.title}`}
            title="Drag card"
            className="text-muted hover:text-text p-1 rounded bg-card/80 cursor-grab active:cursor-grabbing transition-colors"
          >
            <Icon name="grip" size={13} />
          </button>
          <button
            type="button"
            onClick={(e) => { e.stopPropagation(); onAskAgent(card); }}
            title="Ask an agent about this card"
            aria-label="Ask an agent about this card"
            className="text-muted hover:text-accent-text p-1 rounded bg-card/80 transition-colors"
          >
            <Icon name="spark" size={13} />
          </button>
          <button
            ref={menuTriggerRef}
            type="button"
            onClick={(e) => {
              e.stopPropagation();
              setOpenFocusTarget("first");
              setMenuOpen((prev) => !prev);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                e.stopPropagation();
                setOpenFocusTarget("first");
                setMenuOpen(true);
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                e.stopPropagation();
                setOpenFocusTarget("last");
                setMenuOpen(true);
              }
            }}
            className="text-muted hover:text-text p-1 rounded bg-card/80 transition-colors"
            aria-label="Card actions"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            aria-controls={menuOpen ? menuId : undefined}
          >
            <Icon name="dots" size={14} />
          </button>
        </div>
      </div>

      {menuOpen &&
        createPortal(
          <>
            <div
              className="fixed inset-0 z-[80]"
              onClick={(e) => {
                e.stopPropagation();
                closeMenu(false);
              }}
            />
            <div
              ref={menuRef}
              id={menuId}
              role="menu"
              aria-label="Card actions"
              tabIndex={-1}
              className="fixed z-[81] bg-card rounded-lg dialog-elevated border border-border py-1 min-w-[192px] max-h-[calc(100vh-16px)] overflow-y-auto"
              style={{ top: menuPos.top, left: menuPos.left }}
              onClick={(e) => e.stopPropagation()}
              onKeyDown={handleMenuKeyDown}
            >
              <MenuItem onClick={() => { onPlanCard(card); closeMenu(false); }} icon="spark" label="Plan & run" />
              <MenuItem onClick={() => { onAskAgent(card); closeMenu(false); }} icon="comment" label="Ask agent" />
              {otherColumns.length > 0 && onMoveCard && (
                <>
                  <div role="separator" className="border-t border-border my-0.5" />
                  <div role="presentation" className="px-3 py-1 text-[10px] font-semibold uppercase tracking-wider text-muted">
                    Move to
                  </div>
                  {otherColumns.map((col) => (
                    <button
                      key={col.id}
                      type="button"
                      role="menuitem"
                      onClick={() => {
                        onMoveCard(card.id, col.id);
                        closeMenu(false);
                      }}
                      className="w-full text-left px-3 py-1.5 text-[13px] text-text hover:bg-surface focus:bg-surface focus:outline-none flex items-center justify-between gap-2 transition-colors"
                    >
                      <span className="truncate">{col.name}</span>
                      <Icon name="chevR" size={12} className="text-muted shrink-0" />
                    </button>
                  ))}
                </>
              )}
              <div role="separator" className="border-t border-border my-0.5" />
              <MenuItem onClick={() => { onEdit(card); closeMenu(false); }} icon="pencil" label="Edit" />
              <MenuItem onClick={() => { onTogglePin(card.id); closeMenu(false); }} icon="pin" label={card.pinned ? "Unpin" : "Pin"} />
              <MenuItem onClick={() => { onCopyCommitMsg(card); closeMenu(false); }} icon="copy" label="Copy commit msg" />
              <MenuItem onClick={() => { onShowHistory(card.id); closeMenu(false); }} icon="history" label="History" />
              <MenuItem onClick={() => { onShowActivity(card.id); closeMenu(false); }} icon="pulse" label="Activity" />
              <div role="separator" className="border-t border-border my-0.5" />
              <MenuItem onClick={() => { onDelete(card.id); closeMenu(false); }} icon="trash" label="Delete" danger />
            </div>
          </>,
          document.body
        )}

      {/* Description */}
      {showDesc && card.description && (
        <p className="text-xs text-muted mt-1.5 leading-relaxed">{card.description}</p>
      )}

      {/* Checklist — bar carries progress, one quiet count */}
      {checklistTotal > 0 && (
        <div className="mt-2 flex items-center gap-2">
          <div className="h-[3px] flex-1 rounded-full bg-[color-mix(in_srgb,var(--border)_55%,transparent)] overflow-hidden">
            <div
              className={`h-full rounded-full ${checklistDone === checklistTotal ? "bg-success" : "bg-[color-mix(in_srgb,var(--accent)_70%,transparent)]"}`}
              style={{ width: `${checklistPct}%` }}
            />
          </div>
          <span className={`text-[10px] shrink-0 ${checklistDone === checklistTotal ? "text-success" : "text-muted"}`}>
            {checklistDone}/{checklistTotal}
          </span>
        </div>
      )}

      {/* Badges — type, agent, priority, and user labels */}
      <div className="flex flex-wrap items-center gap-1.5 mt-2">
        {cardType && (
          <span className="text-[10px] uppercase font-mono px-1.5 py-0.5 rounded bg-surface border border-border/80 text-muted">
            {cardType}
          </span>
        )}
        {agentBackend && (
          <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-surface border border-accent/40 text-accent-text flex items-center gap-1">
            <span className="w-1.5 h-1.5 rounded-full bg-accent" />
            {agentBackend}
          </span>
        )}
        {card.priority !== "low" && <PriorityBadge priority={card.priority} iconOnly />}
        {displayLabels.map((l) => (
          <LabelChip key={l} name={l} />
        ))}
        {card.labels.filter((l) => !l.startsWith("type:") && !l.startsWith("agent:")).length > 2 && (
          <span className="text-[10px] text-muted">
            +{card.labels.filter((l) => !l.startsWith("type:") && !l.startsWith("agent:")).length - 2}
          </span>
        )}
      </div>

      {/* Meta — icons over words, no divider */}
      <div className="flex items-center justify-between mt-2.5">
        <div className="flex items-center gap-1.5 min-w-0">
          {card.assignee &&
            (agentBackend ? (
              <span
                className="inline-flex items-center gap-1 rounded border border-border/60 px-1 py-0.5 font-mono text-[9px] text-muted"
                title={`Assigned to ${agentBackend}`}
              >
                <Icon name="robot" size={9} />
                {agentBackend}
              </span>
            ) : (
              <Avatar name={card.assignee} />
            ))}
          {card.due_date && (
            <span className={`text-[10px] font-mono inline-flex items-center gap-0.5 ${overdue ? "text-danger" : "text-muted"}`}>
              <Icon name={overdue ? "warn" : "calendar"} size={11} />{card.due_date.slice(5, 10)}
            </span>
          )}
          {(card as any).spec_id && (
            <span className="inline-flex items-center gap-0.5 text-[10px] text-accent-text" title={`Spec: ${(card as any).spec_id}`}>
              <Icon name="link" size={10} />spec
            </span>
          )}
          {blockedBy && (
            <span className="text-[10px] font-semibold uppercase tracking-wide text-danger" title={`Blocked by ${blockedBy}`}>
              Blocked
            </span>
          )}
        </div>
        <div className="flex items-center gap-2 text-[10px] text-muted">
          {card.effort !== undefined && card.effort > 0 && (
            <span className="font-mono inline-flex items-center gap-0.5" title="Effort (points)">
              <Icon name="clock" size={11} /> {card.effort}
            </span>
          )}
          {childCount > 0 && (
            <span className="text-accent inline-flex items-center gap-0.5" title={`${childCount} linked task(s)`}>
              <Icon name="subtasks" size={11} /> {childCount}
            </span>
          )}
          {card.comments.length > 0 && (
            <span className="inline-flex items-center gap-0.5">
              <Icon name="comment" size={11} /> {card.comments.length}
            </span>
          )}
        </div>
      </div>
    </div>
  );
});

function MenuItem({
  onClick,
  icon,
  label,
  danger,
}: {
  onClick: () => void;
  icon: "pencil" | "pin" | "copy" | "history" | "pulse" | "trash" | "spark" | "comment";
  label: string;
  danger?: boolean;
}) {
  return (
    <button
      type="button"
      role="menuitem"
      onClick={onClick}
      className={`w-full text-left px-3 py-1.5 text-[13px] flex items-center gap-2 focus:outline-none transition-colors ${
        danger
          ? "text-danger hover:bg-danger-soft focus:bg-danger-soft"
          : "text-text hover:bg-surface focus:bg-surface"
      }`}
    >
      <Icon name={icon} size={13} />
      {label}
    </button>
  );
}
