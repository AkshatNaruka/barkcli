import React from "react";
import { useRovingTabIndex, type RovingOrientation } from "../lib/useRovingTabIndex";

export interface TabListProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "role"> {
  /** Accessible name for the tablist when no external heading element is referenced. */
  label?: string;
  /** ID of an external element that labels this tablist (sets aria-labelledby). */
  labelledBy?: string;
  /** Layout orientation of the tablist. Defaults to "horizontal". */
  orientation?: RovingOrientation;
  /** Whether arrow navigation wraps around the ends. Defaults to true. */
  loop?: boolean;
  children: React.ReactNode;
}

/**
 * Accessible WAI-ARIA tablist container managing roving arrow/Home/End keyboard
 * navigation across child `role="tab"` buttons.
 */
export function TabList({
  label,
  labelledBy,
  orientation = "horizontal",
  loop = true,
  className = "",
  onKeyDown,
  children,
  ...rest
}: TabListProps) {
  const roving = useRovingTabIndex<HTMLDivElement>({
    orientation,
    loop,
    selector: '[role="tab"]',
  });

  const handleKeyDown: React.KeyboardEventHandler<HTMLDivElement> = (event) => {
    onKeyDown?.(event);
    roving.onKeyDown(event);
  };

  return (
    <div
      {...rest}
      role="tablist"
      aria-label={labelledBy ? undefined : label}
      aria-labelledby={labelledBy}
      aria-orientation={orientation === "vertical" ? "vertical" : undefined}
      className={className}
      onKeyDown={handleKeyDown}
    >
      {children}
    </div>
  );
}

export interface TabProps extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "role" | "type"> {
  /** Whether this tab is currently selected. Only the selected tab participates in the Tab sequence. */
  selected: boolean;
  /** Optional ID of the controlled tabpanel element (sets aria-controls). */
  controls?: string;
  children: React.ReactNode;
}

/**
 * Native `<button role="tab">` primitive with roving `tabIndex` and `aria-selected`.
 */
export function Tab({
  selected,
  controls,
  className = "",
  children,
  ...rest
}: TabProps) {
  return (
    <button
      {...rest}
      type="button"
      role="tab"
      aria-selected={selected}
      aria-controls={controls}
      tabIndex={selected ? 0 : -1}
      className={className}
    >
      {children}
    </button>
  );
}
