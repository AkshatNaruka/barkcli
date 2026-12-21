import { useCallback } from "react";
import type React from "react";

export type RovingOrientation = "horizontal" | "vertical";

export interface UseRovingTabIndexOptions {
  /** Navigation axis: horizontal uses ArrowLeft/ArrowRight, vertical uses ArrowUp/ArrowDown. */
  orientation?: RovingOrientation;
  /** Whether arrow navigation wraps from last item to first and vice versa. Defaults to true. */
  loop?: boolean;
  /** CSS selector matching roving items inside the container. */
  selector: string;
  /** Optional callback invoked after focus moves to a new item. */
  onMove?: (element: HTMLElement, index: number) => void;
}

export function isRovingItemDisabled(element: HTMLElement): boolean {
  if ("disabled" in element && Boolean((element as HTMLButtonElement).disabled)) {
    return true;
  }
  return element.getAttribute("aria-disabled") === "true";
}

export function getEnabledRovingItems(container: HTMLElement | null, selector: string): HTMLElement[] {
  if (!container) return [];
  return Array.from(container.querySelectorAll<HTMLElement>(selector)).filter(
    (element) => !isRovingItemDisabled(element) && !element.hidden && !element.closest("[hidden]")
  );
}

/**
 * Roving tabindex keyboard handler implementing WAI-ARIA arrow, Home, and End navigation
 * with circular wrapping and automatic skipping of disabled items.
 */
export function useRovingTabIndex<T extends HTMLElement = HTMLElement>({
  orientation = "horizontal",
  loop = true,
  selector,
  onMove,
}: UseRovingTabIndexOptions) {
  const onKeyDown = useCallback(
    (event: React.KeyboardEvent<T>) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;

      const nextKey = orientation === "vertical" ? "ArrowDown" : "ArrowRight";
      const prevKey = orientation === "vertical" ? "ArrowUp" : "ArrowLeft";

      let direction: "next" | "prev" | "first" | "last" | null = null;
      if (event.key === nextKey) direction = "next";
      else if (event.key === prevKey) direction = "prev";
      else if (event.key === "Home") direction = "first";
      else if (event.key === "End") direction = "last";

      if (!direction) return;

      const items = getEnabledRovingItems(event.currentTarget, selector);
      if (items.length === 0) return;

      const active = document.activeElement as HTMLElement | null;
      const currentIndex = active ? items.indexOf(active) : -1;

      let nextIndex: number;
      if (direction === "first") {
        nextIndex = 0;
      } else if (direction === "last") {
        nextIndex = items.length - 1;
      } else if (direction === "next") {
        if (currentIndex === -1) {
          nextIndex = 0;
        } else if (currentIndex + 1 < items.length) {
          nextIndex = currentIndex + 1;
        } else {
          nextIndex = loop ? 0 : currentIndex;
        }
      } else {
        if (currentIndex === -1) {
          nextIndex = items.length - 1;
        } else if (currentIndex - 1 >= 0) {
          nextIndex = currentIndex - 1;
        } else {
          nextIndex = loop ? items.length - 1 : currentIndex;
        }
      }

      const target = items[nextIndex];
      if (!target) return;

      event.preventDefault();
      target.focus();
      onMove?.(target, nextIndex);
    },
    [orientation, loop, selector, onMove]
  );

  return { onKeyDown };
}
