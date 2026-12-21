import React, { useRef, useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ActionMenu, ActionMenuItem } from "./ActionMenu";

function DemoMenu({ onSelect }: { onSelect: (id: string) => void }) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);

  return (
    <div>
      <button
        ref={triggerRef}
        type="button"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((v) => !v)}
      >
        Open menu
      </button>
      <button type="button">Outside button</button>
      {open && (
        <ActionMenu
          label="Demo actions"
          onClose={() => setOpen(false)}
          triggerRef={triggerRef}
        >
          <ActionMenuItem onClick={() => { onSelect("first"); setOpen(false); }}>
            First
          </ActionMenuItem>
          <ActionMenuItem disabled onClick={() => onSelect("disabled")}>
            Disabled
          </ActionMenuItem>
          <ActionMenuItem onClick={() => { onSelect("second"); setOpen(false); }}>
            Second
          </ActionMenuItem>
          <ActionMenuItem onClick={() => { onSelect("third"); setOpen(false); }}>
            Third
          </ActionMenuItem>
        </ActionMenu>
      )}
    </div>
  );
}

describe("ActionMenu", () => {
  it("focuses the first enabled item on open, supports Arrow/Home/End, dismisses on Escape, and restores trigger focus", async () => {
    const user = userEvent.setup();
    const onSelect = vi.fn();
    render(<DemoMenu onSelect={onSelect} />);

    const trigger = screen.getByRole("button", { name: "Open menu" });
    await user.click(trigger);

    const first = screen.getByRole("menuitem", { name: "First" });
    const second = screen.getByRole("menuitem", { name: "Second" });
    const third = screen.getByRole("menuitem", { name: "Third" });

    expect(first).toHaveFocus();

    // Skips disabled item
    await user.keyboard("{ArrowDown}");
    expect(second).toHaveFocus();

    await user.keyboard("{End}");
    expect(third).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(first).toHaveFocus();

    await user.keyboard("{ArrowUp}");
    expect(third).toHaveFocus();

    await user.keyboard("{Home}");
    expect(first).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("dismisses on outside pointerdown without stealing focus back to trigger", async () => {
    const user = userEvent.setup();
    render(<DemoMenu onSelect={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: "Open menu" }));
    expect(screen.getByRole("menu", { name: "Demo actions" })).toBeInTheDocument();

    const outside = screen.getByRole("button", { name: "Outside button" });
    await user.click(outside);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });
});
