import React, { useEffect, useRef } from "react";
import { createPortal } from "react-dom";

export type AccessibleDialogVariant = "modal" | "top-modal" | "drawer";

type AccessibleDialogLabelProps =
  | { label: string; labelledBy?: string }
  | { label?: string; labelledBy: string };

export type AccessibleDialogProps = AccessibleDialogLabelProps & {
  onClose: () => void;
  children: React.ReactNode;
  className?: string;
  scrimClassName?: string;
  variant?: AccessibleDialogVariant;
  initialFocusRef?: React.RefObject<HTMLElement | null>;
  dismissible?: boolean;
};

const FOCUSABLE_SELECTOR = [
  "button:not([disabled])",
  "a[href]",
  'input:not([disabled]):not([type="hidden"])',
  "select:not([disabled])",
  "textarea:not([disabled])",
  "summary",
  '[tabindex]:not([tabindex="-1"])',
  '[contenteditable="true"]',
].join(", ");

const dialogStack: symbol[] = [];

function isElementVisible(element: HTMLElement, root: HTMLElement | null): boolean {
  if (element.closest("[hidden]") || element.closest("[inert]")) return false;
  if (element.closest("details:not([open])") && element.tagName !== "SUMMARY") return false;
  if (element.hasAttribute("disabled")) return false;

  const rawTabIndex = element.getAttribute("tabindex");
  if (rawTabIndex !== null) {
    const parsed = Number(rawTabIndex);
    if (!Number.isNaN(parsed) && parsed < 0) return false;
  }

  const computed = window.getComputedStyle(element);
  if (computed.visibility === "hidden" || computed.visibility === "collapse") return false;

  let current: HTMLElement | null = element;
  while (current && current !== root) {
    if (current.style.display === "none" || window.getComputedStyle(current).display === "none") {
      return false;
    }
    current = current.parentElement;
  }

  return true;
}

export function AccessibleDialog({
  label,
  labelledBy,
  onClose,
  children,
  className = "",
  scrimClassName = "",
  variant = "modal",
  initialFocusRef,
  dismissible = true,
}: AccessibleDialogProps) {
  const dialog = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  const dismissibleRef = useRef(dismissible);
  dismissibleRef.current = dismissible;
  const initialFocus = useRef(initialFocusRef);
  initialFocus.current = initialFocusRef;
  const previousFocusRef = useRef<HTMLElement | null | undefined>(undefined);
  if (previousFocusRef.current === undefined) {
    previousFocusRef.current =
      typeof document !== "undefined" ? (document.activeElement as HTMLElement | null) : null;
  }

  useEffect(() => {
    const token = Symbol("AccessibleDialog");
    dialogStack.push(token);

    const previous = previousFocusRef.current ?? null;
    const container = dialog.current;
    const siblings = Array.from(document.body.children).filter(
      (element) => !element.contains(container)
    );
    const saved = siblings.map((element) => [element, element.hasAttribute("inert")] as const);
    saved.forEach(([element]) => element.setAttribute("inert", ""));

    const focusable = () =>
      Array.from(container?.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR) || []).filter(
        (element) => isElementVisible(element, container)
      );

    const explicitInitial = initialFocus.current?.current;
    if (explicitInitial && container?.contains(explicitInitial) && isElementVisible(explicitInitial, container)) {
      explicitInitial.focus();
    } else if (
      container &&
      document.activeElement instanceof HTMLElement &&
      container.contains(document.activeElement) &&
      document.activeElement !== container
    ) {
      // Focus is already inside the dialog (e.g. React autoFocus) — keep it.
    } else {
      const autoFocusEl = container?.querySelector<HTMLElement>("[autofocus]");
      if (autoFocusEl && isElementVisible(autoFocusEl, container)) {
        autoFocusEl.focus();
      } else {
        (focusable()[0] || container)?.focus();
      }
    }

    const key = (event: KeyboardEvent) => {
      if (dialogStack[dialogStack.length - 1] !== token) return;
      if (event.defaultPrevented || event.isComposing) return;
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
        if (dismissibleRef.current) close.current();
        return;
      }
      if (event.key !== "Tab") return;
      const items = focusable();
      if (!items.length) {
        event.preventDefault();
        container?.focus();
        return;
      }
      const active = document.activeElement;
      if (!container?.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? items[items.length - 1] : items[0]).focus();
        return;
      }
      if (event.shiftKey && (active === items[0] || active === container)) {
        event.preventDefault();
        items[items.length - 1].focus();
      } else if (!event.shiftKey && active === items[items.length - 1]) {
        event.preventDefault();
        items[0].focus();
      }
    };

    // Inner controls get first refusal (for example Escape to cancel a rename).
    document.addEventListener("keydown", key);
    return () => {
      const idx = dialogStack.lastIndexOf(token);
      if (idx !== -1) dialogStack.splice(idx, 1);
      document.removeEventListener("keydown", key);
      saved.forEach(([element, wasInert]) => {
        if (!wasInert) element.removeAttribute("inert");
      });
      if (previous?.isConnected) previous.focus();
    };
  }, []);

  const variantScrimClass =
    variant === "top-modal"
      ? "bark-dialog-scrim-top"
      : variant === "drawer"
        ? "bark-dialog-scrim-drawer"
        : "";
  const variantDialogClass = variant === "drawer" ? "bark-dialog-drawer" : "";

  return createPortal(
    <div
      className={`bark-dialog-scrim ${variantScrimClass} ${scrimClassName}`.trim()}
      onMouseDown={(event) => {
        if (event.currentTarget === event.target && dismissible) onClose();
      }}
    >
      <div
        ref={dialog}
        className={`bark-dialog ${variantDialogClass} ${className}`.trim()}
        role="dialog"
        aria-modal="true"
        aria-label={labelledBy ? undefined : label}
        aria-labelledby={labelledBy}
        tabIndex={-1}
      >
        {children}
      </div>
    </div>,
    document.body
  );
}
