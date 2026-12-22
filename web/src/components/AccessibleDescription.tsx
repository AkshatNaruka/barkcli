import React, { useId } from "react";

/**
 * Visually hidden supplementary description linked to an interactive control
 * via `aria-describedby` (WCAG 2.2 Technique ARIA1). Render as a sibling of
 * the control rather than inside it so the description does not alter the
 * control's accessible name.
 */
export function AccessibleDescription({
  id,
  children,
}: {
  id: string;
  children?: React.ReactNode;
}) {
  if (children == null || children === "" || children === false) {
    return null;
  }
  return (
    <span id={id} className="sr-only">
      {children}
    </span>
  );
}

/**
 * Generates a stable `useId()`-backed description element and matching
 * `aria-describedby` prop object so controls can keep their visible text as
 * the accessible name (WCAG 2.2 SC 2.5.3 Label in Name) while still exposing
 * supplementary context to assistive technologies.
 */
export function useAccessibleDescription(text?: string | null) {
  const id = useId();
  const trimmed = text?.trim() || "";
  const hasDescription = trimmed.length > 0;

  return {
    id: hasDescription ? id : undefined,
    describedByProps: hasDescription ? ({ "aria-describedby": id } as const) : {},
    description: hasDescription ? (
      <AccessibleDescription id={id}>{trimmed}</AccessibleDescription>
    ) : null,
  };
}
