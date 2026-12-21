"use client";

import React, { useEffect, useRef } from "react";

export interface NativeDialogProps {
  open: boolean;
  onClose: () => void;
  labelledBy: string;
  returnFocusTo?: React.RefObject<HTMLElement | null>;
  className?: string;
  children: React.ReactNode;
}

/**
 * Zero-dependency accessible modal dialog backed by the native HTML <dialog>
 * element and showModal(). Handles Escape (via native cancel), backdrop click
 * dismissal, inert background, and consistent focus restoration on close.
 */
export function NativeDialog({
  open,
  onClose,
  labelledBy,
  returnFocusTo,
  className = "",
  children,
}: NativeDialogProps) {
  const dialogRef = useRef<HTMLDialogElement>(null);
  const previousFocusRef = useRef<HTMLElement | null>(null);
  const wasOpenRef = useRef(false);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (open) {
      if (!wasOpenRef.current) {
        previousFocusRef.current =
          document.activeElement instanceof HTMLElement
            ? document.activeElement
            : null;
      }
      if (!dialog.open) {
        dialog.showModal();
      }
      wasOpenRef.current = true;
    } else if (wasOpenRef.current) {
      wasOpenRef.current = false;
      if (dialog.open) {
        dialog.close();
      }
      const target = returnFocusTo?.current ?? previousFocusRef.current;
      if (target && target.isConnected) {
        target.focus();
      }
      previousFocusRef.current = null;
    }
  }, [open, returnFocusTo]);

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby={labelledBy}
      onCancel={(event) => {
        event.preventDefault();
        onClose();
      }}
      onClick={(event) => {
        if (event.target === dialogRef.current) {
          onClose();
        }
      }}
      className="m-auto w-full max-w-md bg-transparent p-4 text-paper backdrop:bg-black/70 backdrop:backdrop-blur-sm"
    >
      <div
        className={`relative w-full rounded-2xl border border-white/15 bg-[#0B0D13] p-6 shadow-2xl ${className}`.trim()}
      >
        {children}
      </div>
    </dialog>
  );
}
