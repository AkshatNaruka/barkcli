import React, { useId } from "react";

export function AccessibleDescription({
  id,
  children,
}: {
  id: string;
  children: React.ReactNode;
}) {
  return (
    <span id={id} className="sr-only">
      {children}
    </span>
  );
}

/**
 * Generates a stable visually-hidden description element and `aria-describedby`
 * reference so interactive controls can keep their accessible name aligned with
 * visible text while still exposing supplementary context to assistive tech.
 */
export function useAccessibleDescription(text?: string | null): {
  id: string;
  describedBy: string | undefined;
  description: React.ReactNode;
} {
  const id = useId();
  const trimmed = text?.trim() || "";
  if (!trimmed) {
    return { id, describedBy: undefined, description: null };
  }
  return {
    id,
    describedBy: id,
    description: <AccessibleDescription id={id}>{trimmed}</AccessibleDescription>,
  };
}
