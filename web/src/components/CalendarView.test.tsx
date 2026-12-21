import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CalendarView } from "./CalendarView";
import type { Board, Card } from "../lib/types";

function makeCard(id: string, title: string, dueDate: string): Card {
  return {
    id,
    title,
    description: "",
    column: "todo",
    priority: "medium",
    labels: [],
    checklist: [],
    comments: [],
    attachments: [],
    links: [],
    acceptance_criteria: [],
    pinned: false,
    due_date: dueDate,
    created_at: "2026-12-01T00:00:00Z",
    updated_at: "2026-12-01T00:00:00Z",
  };
}

describe("CalendarView keyboard accessibility", () => {
  it("provides a dedicated native button per day header without nesting CardChip or +more buttons", async () => {
    const user = userEvent.setup();
    const onAddCard = vi.fn();
    const onEditCard = vi.fn();

    const now = new Date();
    const y = now.getFullYear();
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const targetDate = `${y}-${m}-15`;

    const board: Board = {
      title: "dev",
      columns: [
        { id: "todo", name: "To Do" },
        { id: "doing", name: "Doing" },
        { id: "done", name: "Done" },
      ],
      cards: [
        makeCard("c1", "First card", targetDate),
        makeCard("c2", "Second card", targetDate),
        makeCard("c3", "Third card", targetDate),
        makeCard("c4", "Fourth card", targetDate),
      ],
    };

    render(
      <CalendarView
        board={board}
        sprints={[]}
        onAddCard={onAddCard}
        onEditCard={onEditCard}
      />
    );

    const addBtn = screen.getByRole("button", { name: `Add card on ${targetDate}` });
    expect(addBtn.tagName).toBe("BUTTON");
    expect(addBtn).toHaveAttribute("type", "button");

    const cardChipBtn = screen.getByRole("button", { name: "First card" });
    const moreBtn = screen.getByRole("button", { name: "+1 more" });

    // No nested interactive controls.
    expect(addBtn).not.toContainElement(cardChipBtn);
    expect(addBtn).not.toContainElement(moreBtn);
    expect(cardChipBtn.parentElement?.closest("button")).toBeNull();

    // Activate add-card button with Enter and Space.
    addBtn.focus();
    await user.keyboard("{Enter}");
    expect(onAddCard).toHaveBeenCalledWith(targetDate);

    await user.keyboard(" ");
    expect(onAddCard).toHaveBeenCalledTimes(2);

    // Activate card chip with Enter without triggering onAddCard.
    onAddCard.mockClear();
    cardChipBtn.focus();
    await user.keyboard("{Enter}");
    expect(onEditCard).toHaveBeenCalledWith(expect.objectContaining({ id: "c1" }));
    expect(onAddCard).not.toHaveBeenCalled();
  });

  it("opens the day modal in an AccessibleDialog with Escape dismissal and focus restore", async () => {
    const user = userEvent.setup();
    const now = new Date();
    const y = now.getFullYear();
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const targetDate = `${y}-${m}-15`;

    const board: Board = {
      title: "dev",
      columns: [
        { id: "todo", name: "To Do" },
        { id: "doing", name: "Doing" },
        { id: "done", name: "Done" },
      ],
      cards: [
        makeCard("c1", "First card", targetDate),
        makeCard("c2", "Second card", targetDate),
        makeCard("c3", "Third card", targetDate),
        makeCard("c4", "Fourth card", targetDate),
      ],
    };

    const { container } = render(
      <CalendarView
        board={board}
        sprints={[]}
        onAddCard={vi.fn()}
        onEditCard={vi.fn()}
      />
    );

    const moreBtn = screen.getByRole("button", { name: "+1 more" });
    await user.click(moreBtn);

    const dialog = screen.getByRole("dialog", { name: targetDate });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog).toHaveAttribute("aria-labelledby");
    expect(container).toHaveAttribute("inert");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: targetDate })).not.toBeInTheDocument();
    expect(container).not.toHaveAttribute("inert");
    expect(moreBtn).toHaveFocus();
  });
});
