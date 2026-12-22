import React from "react";
import { Icon } from "./Icon";

export interface ClosableTabProps {
  id?: string;
  label: string;
  icon?: React.ReactNode;
  selected: boolean;
  onSelect: () => void;
  onClose: () => void;
  closeLabel?: string;
  ariaControls?: string;
  className?: string;
}

/**
 * Shared accessible closable tab primitive for use inside a `role="tablist"`
 * container. Renders a non-interactive wrapper with two sibling native
 * `<button type="button">` elements (never nesting interactive controls):
 *  1. The tab button (`role="tab"`, `aria-selected`, roving `tabIndex`, and
 *     ArrowLeft / ArrowRight / Home / End navigation).
 *  2. The sibling close button (`aria-label` and `focus-visible:opacity-100`).
 */
export function ClosableTab({
  id,
  label,
  icon,
  selected,
  onSelect,
  onClose,
  closeLabel,
  ariaControls,
  className = "",
}: ClosableTabProps) {
  const resolvedCloseLabel = closeLabel ?? `Close ${label}`;

  const handleKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      onClose();
      return;
    }
    if (
      event.key !== "ArrowRight" &&
      event.key !== "ArrowLeft" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }

    const tablist = event.currentTarget.closest('[role="tablist"]');
    if (!tablist) return;

    const tabs = Array.from(
      tablist.querySelectorAll<HTMLButtonElement>('[role="tab"]:not([disabled])')
    );
    if (tabs.length === 0) return;

    const currentIndex = tabs.indexOf(event.currentTarget);
    if (currentIndex === -1) return;

    let nextIndex = currentIndex;
    if (event.key === "ArrowRight") {
      nextIndex = (currentIndex + 1) % tabs.length;
    } else if (event.key === "ArrowLeft") {
      nextIndex = (currentIndex - 1 + tabs.length) % tabs.length;
    } else if (event.key === "Home") {
      nextIndex = 0;
    } else if (event.key === "End") {
      nextIndex = tabs.length - 1;
    }

    event.preventDefault();
    const nextTab = tabs[nextIndex];
    if (nextTab && nextTab !== event.currentTarget) {
      nextTab.focus();
      nextTab.click();
    }
  };

  return (
    <div
      className={`group flex h-6 items-center gap-0.5 rounded-md pl-2 pr-1 text-[11px] font-medium transition-colors select-none ${
        selected
          ? "border border-border/80 bg-surface text-text shadow-xs"
          : "border border-transparent text-muted hover:bg-surface/50 hover:text-text"
      } ${className}`.trim()}
    >
      <button
        type="button"
        role="tab"
        id={id}
        aria-selected={selected}
        aria-controls={ariaControls}
        tabIndex={selected ? 0 : -1}
        onClick={onSelect}
        onKeyDown={handleKeyDown}
        className="flex items-center gap-1.5 rounded-sm bg-transparent border-0 p-0 text-inherit font-[inherit] cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/70 focus-visible:ring-offset-1 focus-visible:ring-offset-bg"
      >
        {icon}
        <span>{label}</span>
      </button>
      <button
        type="button"
        onClick={onClose}
        title={resolvedCloseLabel}
        aria-label={resolvedCloseLabel}
        className="ml-0.5 rounded p-0.5 text-muted-subtle opacity-60 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/70 hover:bg-white/[0.1] hover:text-text cursor-pointer transition-colors"
      >
        <Icon name="x" size={10} />
      </button>
    </div>
  );
}
