import React from "react";

export interface InteractiveRowProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "type"> {
  /**
   * When false, renders a non-interactive <div> without click handlers,
   * disclosure attributes, or a keyboard tab stop. Defaults to true.
   */
  interactive?: boolean;
  children: React.ReactNode;
}

/**
 * Shared accessible row primitive. Renders a full-width, left-aligned native
 * `<button type="button">` with consistent focus-visible styling when
 * interactive, or a plain `<div>` when `interactive={false}`.
 */
export const InteractiveRow = React.forwardRef<
  HTMLButtonElement | HTMLDivElement,
  InteractiveRowProps
>(function InteractiveRow(
  {
    interactive = true,
    className = "",
    children,
    onClick,
    disabled,
    "aria-expanded": ariaExpanded,
    "aria-controls": ariaControls,
    ...rest
  },
  ref
) {
  if (!interactive) {
    const divProps = rest as React.HTMLAttributes<HTMLDivElement>;
    return (
      <div
        ref={ref as React.Ref<HTMLDivElement>}
        className={className}
        {...divProps}
      >
        {children}
      </div>
    );
  }

  const baseClasses =
    "w-full text-left font-[inherit] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-accent/70 focus-visible:ring-offset-1 focus-visible:ring-offset-bg";

  return (
    <button
      ref={ref as React.Ref<HTMLButtonElement>}
      type="button"
      onClick={onClick}
      disabled={disabled}
      aria-expanded={ariaExpanded}
      aria-controls={ariaControls}
      className={className ? `${baseClasses} ${className}` : baseClasses}
      {...rest}
    >
      {children}
    </button>
  );
});
