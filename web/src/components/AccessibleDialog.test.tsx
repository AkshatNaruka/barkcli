import React, { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AccessibleDialog } from "./AccessibleDialog";

describe("AccessibleDialog", () => {
  it("sets role, aria-modal, aria-label, and aria-labelledby appropriately", () => {
    const { rerender } = render(
      <AccessibleDialog label="Settings" onClose={vi.fn()}>
        <button type="button">Action</button>
      </AccessibleDialog>
    );

    const dialog = screen.getByRole("dialog", { name: "Settings" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("aria-label", "Settings");
    expect(dialog).not.toHaveAttribute("aria-labelledby");

    rerender(
      <AccessibleDialog labelledBy="custom-heading" onClose={vi.fn()}>
        <h2 id="custom-heading">Custom Heading</h2>
        <button type="button">Action</button>
      </AccessibleDialog>
    );

    const labelledDialog = screen.getByRole("dialog", { name: "Custom Heading" });
    expect(labelledDialog).toHaveAttribute("aria-labelledby", "custom-heading");
    expect(labelledDialog).not.toHaveAttribute("aria-label");
  });

  it("applies variant and scrimClassName modifiers", () => {
    const { rerender } = render(
      <AccessibleDialog
        label="Top modal"
        variant="top-modal"
        scrimClassName="custom-scrim"
        onClose={vi.fn()}
      >
        <button type="button">OK</button>
      </AccessibleDialog>
    );

    let dialog = screen.getByRole("dialog", { name: "Top modal" });
    expect(dialog.parentElement).toHaveClass("bark-dialog-scrim", "bark-dialog-scrim-top", "custom-scrim");

    rerender(
      <AccessibleDialog
        label="Side drawer"
        variant="drawer"
        scrimClassName="drawer-extra"
        onClose={vi.fn()}
      >
        <button type="button">Close</button>
      </AccessibleDialog>
    );

    dialog = screen.getByRole("dialog", { name: "Side drawer" });
    expect(dialog).toHaveClass("bark-dialog", "bark-dialog-drawer");
    expect(dialog.parentElement).toHaveClass("bark-dialog-scrim", "bark-dialog-scrim-drawer", "drawer-extra");
  });

  it("focuses initialFocusRef instead of the first focusable button", () => {
    function Harness() {
      const inputRef = useRef<HTMLInputElement>(null);
      return (
        <AccessibleDialog label="Form dialog" onClose={vi.fn()} initialFocusRef={inputRef}>
          <button type="button">Close</button>
          <input ref={inputRef} aria-label="Primary input" />
        </AccessibleDialog>
      );
    }

    render(<Harness />);
    expect(screen.getByLabelText("Primary input")).toHaveFocus();
  });

  it("preserves React autoFocus on a primary input instead of focusing a header close button", () => {
    render(
      <AccessibleDialog label="AutoFocus form" onClose={vi.fn()}>
        <button type="button">Close</button>
        <input aria-label="Title" autoFocus />
      </AccessibleDialog>
    );

    expect(screen.getByLabelText("Title")).toHaveFocus();
  });

  it("includes tabindex=0 and contenteditable=true while skipping invisible elements in Tab order", () => {
    render(
      <AccessibleDialog label="Focus order" onClose={vi.fn()}>
        <button type="button" hidden>Hidden button</button>
        <button type="button" style={{ display: "none" }}>Display none button</button>
        <button type="button" style={{ visibility: "hidden" }}>Invisible button</button>
        <div tabIndex={0} data-testid="custom-tab">Custom focusable</div>
        <div tabIndex={-1} data-testid="non-tab">Not tabbable</div>
        <div contentEditable="true" data-testid="editable" suppressContentEditableWarning>
          Editable
        </div>
      </AccessibleDialog>
    );

    const customTab = screen.getByTestId("custom-tab");
    const editable = screen.getByTestId("editable");

    // First visible focusable element should be focused on mount.
    expect(customTab).toHaveFocus();

    // Shift+Tab from first wraps to last focusable ([contenteditable="true"]).
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(editable).toHaveFocus();

    // Tab from last wraps back to first focusable ([tabindex="0"]).
    fireEvent.keyDown(document, { key: "Tab" });
    expect(customTab).toHaveFocus();
  });

  it("marks existing document.body siblings inert without retroactively marking post-mount siblings inert", () => {
    const { container, unmount } = render(
      <div>
        <button type="button">Background trigger</button>
        <AccessibleDialog label="Modal" onClose={vi.fn()}>
          <button type="button">Inside</button>
        </AccessibleDialog>
      </div>
    );

    expect(container).toHaveAttribute("inert");

    // Simulate a status toast portaled into document.body after the dialog mounted.
    const toast = document.createElement("div");
    toast.setAttribute("role", "status");
    document.body.appendChild(toast);
    expect(toast).not.toHaveAttribute("inert");

    unmount();
    expect(container).not.toHaveAttribute("inert");
    toast.remove();
  });

  it("blocks Escape and backdrop clicks when dismissible is false while keeping Tab trapped", () => {
    const onClose = vi.fn();
    const { rerender } = render(
      <AccessibleDialog label="Busy modal" onClose={onClose} dismissible={false}>
        <button type="button">First</button>
        <button type="button">Second</button>
      </AccessibleDialog>
    );

    const dialog = screen.getByRole("dialog", { name: "Busy modal" });
    const first = screen.getByRole("button", { name: "First" });
    const second = screen.getByRole("button", { name: "Second" });

    expect(first).toHaveFocus();

    // Escape is ignored while non-dismissible.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();

    // Backdrop mousedown is ignored while non-dismissible.
    fireEvent.mouseDown(dialog.parentElement!);
    expect(onClose).not.toHaveBeenCalled();

    // Tab trapping still works while non-dismissible.
    fireEvent.keyDown(document, { key: "Tab", shiftKey: true });
    expect(second).toHaveFocus();

    // Once dismissible becomes true, Escape and backdrop mousedown dismiss.
    rerender(
      <AccessibleDialog label="Busy modal" onClose={onClose} dismissible={true}>
        <button type="button">First</button>
        <button type="button">Second</button>
      </AccessibleDialog>
    );

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);

    fireEvent.mouseDown(dialog.parentElement!);
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("closes only the topmost stacked dialog on Escape and restores focus layer by layer", async () => {
    const user = userEvent.setup();

    function StackedHarness() {
      const [drawerOpen, setDrawerOpen] = useState(false);
      const [modalOpen, setModalOpen] = useState(false);

      return (
        <div>
          <button type="button" onClick={() => setDrawerOpen(true)}>
            Open drawer
          </button>
          {drawerOpen && (
            <AccessibleDialog
              variant="drawer"
              label="Commit diff"
              onClose={() => setDrawerOpen(false)}
            >
              <button type="button" onClick={() => setModalOpen(true)}>
                Assign to agent
              </button>
            </AccessibleDialog>
          )}
          {modalOpen && (
            <AccessibleDialog
              label="Assign modal"
              onClose={() => setModalOpen(false)}
            >
              <input aria-label="Task title" autoFocus />
              <button type="button" onClick={() => setModalOpen(false)}>
                Cancel
              </button>
            </AccessibleDialog>
          )}
        </div>
      );
    }

    const { container } = render(<StackedHarness />);
    const openDrawerBtn = screen.getByRole("button", { name: "Open drawer" });

    await user.click(openDrawerBtn);
    const assignTrigger = screen.getByRole("button", { name: "Assign to agent" });
    expect(assignTrigger).toHaveFocus();
    expect(container).toHaveAttribute("inert");

    await user.click(assignTrigger);
    expect(screen.getByRole("dialog", { name: "Assign modal" })).toBeInTheDocument();
    expect(screen.getByLabelText("Task title")).toHaveFocus();

    // First Escape closes only the topmost modal; drawer stays open and receives focus back.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Assign modal" })).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Commit diff" })).toBeInTheDocument();
    expect(assignTrigger).toHaveFocus();
    expect(container).toHaveAttribute("inert");

    // Second Escape closes the drawer and restores focus to the original trigger.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Commit diff" })).not.toBeInTheDocument();
    expect(container).not.toHaveAttribute("inert");
    expect(openDrawerBtn).toHaveFocus();
  });
});
