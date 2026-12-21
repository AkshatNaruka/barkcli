import React, { useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { getEnabledRovingItems, useRovingTabIndex } from "../lib/useRovingTabIndex";

const MENU_ITEM_SELECTOR = '[role="menuitem"], [role="menuitemradio"]';

export interface ActionMenuProps extends Omit<React.HTMLAttributes<HTMLDivElement>, "role"> {
  /** Accessible name for the menu. */
  label: string;
  /** Called when the menu should close (Escape, outside pointerdown, or resize if enabled). */
  onClose: () => void;
  /** Optional ref to the invoking trigger button for focus restoration and toggle-click exclusion. */
  triggerRef?: React.RefObject<HTMLElement | null>;
  /** Whether to restore focus to the trigger when the menu closes. Defaults to true. */
  restoreFocus?: boolean;
  /** Whether to render the menu into document.body via createPortal. Defaults to false. */
  portal?: boolean;
  /** Whether to close the menu when the window resizes. Defaults to false. */
  closeOnResize?: boolean;
  children: React.ReactNode;
}

/**
 * Accessible WAI-ARIA menu container with vertical roving arrow/Home/End navigation,
 * focus-on-open, Escape and outside-pointer dismissal, and focus restoration.
 */
export function ActionMenu({
  label,
  onClose,
  triggerRef,
  restoreFocus = true,
  portal = false,
  closeOnResize = false,
  className = "",
  onKeyDown,
  children,
  ...rest
}: ActionMenuProps) {
  const menuRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef(onClose);
  closeRef.current = onClose;
  const restoreFocusRef = useRef(restoreFocus);
  restoreFocusRef.current = restoreFocus;
  const dismissedByOutsidePointer = useRef(false);

  const roving = useRovingTabIndex<HTMLDivElement>({
    orientation: "vertical",
    loop: true,
    selector: MENU_ITEM_SELECTOR,
  });

  useEffect(() => {
    const previous = (triggerRef?.current ?? document.activeElement) as HTMLElement | null;
    const container = menuRef.current;
    dismissedByOutsidePointer.current = false;

    const items = getEnabledRovingItems(container, MENU_ITEM_SELECTOR);
    const checkedItem = items.find((item) => item.getAttribute("aria-checked") === "true");
    (checkedItem ?? items[0] ?? container)?.focus();

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node | null;
      if (!target) return;
      if (container?.contains(target) || triggerRef?.current?.contains(target)) return;
      dismissedByOutsidePointer.current = true;
      closeRef.current();
    };

    const onDocumentKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        dismissedByOutsidePointer.current = false;
        closeRef.current();
      }
    };

    const onResize = () => {
      dismissedByOutsidePointer.current = true;
      closeRef.current();
    };

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onDocumentKeyDown, true);
    if (closeOnResize) window.addEventListener("resize", onResize);

    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onDocumentKeyDown, true);
      if (closeOnResize) window.removeEventListener("resize", onResize);

      if (restoreFocusRef.current && !dismissedByOutsidePointer.current) {
        const target = triggerRef?.current ?? previous;
        if (target?.isConnected) target.focus();
      }
    };
  }, [triggerRef, closeOnResize]);

  const handleKeyDown: React.KeyboardEventHandler<HTMLDivElement> = (event) => {
    onKeyDown?.(event);
    roving.onKeyDown(event);
  };

  const content = (
    <div
      {...rest}
      ref={menuRef}
      role="menu"
      aria-label={label}
      tabIndex={-1}
      className={className}
      onKeyDown={handleKeyDown}
    >
      {children}
    </div>
  );

  return portal ? createPortal(content, document.body) : content;
}

export interface ActionMenuItemProps
  extends Omit<React.ButtonHTMLAttributes<HTMLButtonElement>, "role" | "type"> {
  role?: "menuitem" | "menuitemradio";
  checked?: boolean;
  children: React.ReactNode;
}

/**
 * Native `<button>` item for use inside `ActionMenu`.
 */
export function ActionMenuItem({
  role = "menuitem",
  checked,
  children,
  ...rest
}: ActionMenuItemProps) {
  return (
    <button
      {...rest}
      type="button"
      role={role}
      aria-checked={role === "menuitemradio" ? Boolean(checked) : undefined}
      tabIndex={-1}
    >
      {children}
    </button>
  );
}
