import React from "react";

export interface IconButtonProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "aria-label" | "title"> {
  /** Required accessible name announced to assistive technologies. */
  label: string;
  /** Optional hover tooltip text; defaults to `label`. */
  tooltip?: string;
}

/**
 * Accessible button wrapper for icon-only actions. Enforces an explicit
 * `aria-label` at compile time, sets `title` for pointer tooltips, and
 * defaults `type="button"` to prevent accidental form submission.
 */
export const IconButton = React.forwardRef<HTMLButtonElement, IconButtonProps>(
  function IconButton({ label, tooltip, type = "button", children, ...props }, ref) {
    return (
      <button
        ref={ref}
        type={type}
        aria-label={label}
        title={tooltip ?? label}
        {...props}
      >
        {children}
      </button>
    );
  }
);
