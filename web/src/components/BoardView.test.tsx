import { describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BoardView } from "./BoardView";
import type { Board, Card } from "../lib/types";

function makeCard(overrides: Partial<Card> = {}): Card {
  const now = new Date().toISOString();
  return {
    id: "card-1",
    title: "Add OAuth login",
    description: "Support OAuth 2.0 PKCE login flow",
    column: "todo",
    priority: "high",
    labels: ["auth"],
    checklist: [],
    comments: [],
    attachments: [],
    links: [],
    acceptance_criteria: [],
    pinned: false,
    created_at: now,
    updated_at: now,
    ...overrides,
  };
}

function makeBoard(cards: Card[] = [makeCard()]): Board {
  return {
    title: "dev",
    columns: [
      { id: "todo", name: "Todo" },
      { id: "doing", name: "Doing" },
      { id: "review", name: "Review" },
      { id: "done", name: "Done" },
    ],
    cards,
  };
}

function renderBoard(board = makeBoard(), onMoveCard = vi.fn(), onEditCard = vi.fn()) {
  const result = render(
    <BoardView
      board={board}
      onMoveCard={onMoveCard}
      onTogglePin={vi.fn()}
      onAddCard={vi.fn()}
      onAddToColumn={vi.fn()}
      onEditCard={onEditCard}
      onDeleteCard={vi.fn()}
      onShowHistory={vi.fn()}
      onShowActivity={vi.fn()}
      onCopyCommitMsg={vi.fn()}
      onPlanCard={vi.fn()}
      onAskAgent={vi.fn()}
    />
  );
  return { ...result, onMoveCard, onEditCard };
}

describe("BoardView accessibility", () => {
  it("renders a dedicated drag handle button without nesting interactive elements inside role=button", () => {
    renderBoard();

    const dragHandle = screen.getByRole("button", { name: "Drag Add OAuth login" });
    expect(dragHandle.tagName).toBe("BUTTON");
    expect(dragHandle).toHaveAttribute("aria-roledescription", "sortable");

    const titleBtn = screen.getByRole("button", { name: "Add OAuth login" });
    const askBtn = screen.getByRole("button", { name: "Ask an agent about this card" });
    const actionsBtn = screen.getByRole("button", { name: "Card actions" });

    // None of the card's interactive buttons should have an ancestor with role="button"
    for (const btn of [dragHandle, titleBtn, askBtn, actionsBtn]) {
      expect(btn.parentElement?.closest('[role="button"]')).toBeNull();
    }

    // Toolbar reveals on keyboard focus via group-focus-within
    expect(actionsBtn.parentElement?.className).toContain("group-focus-within:opacity-100");
  });

  it("toggles card description with keyboard Enter and Space on the native title button", async () => {
    const user = userEvent.setup();
    renderBoard();

    const titleBtn = screen.getByRole("button", { name: "Add OAuth login" });
    expect(titleBtn).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("Support OAuth 2.0 PKCE login flow")).not.toBeInTheDocument();

    titleBtn.focus();
    await user.keyboard("{Enter}");
    expect(titleBtn).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Support OAuth 2.0 PKCE login flow")).toBeInTheDocument();

    await user.keyboard(" ");
    expect(titleBtn).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByText("Support OAuth 2.0 PKCE login flow")).not.toBeInTheDocument();
  });

  it("omits aria-expanded on the title button when a card has no description", () => {
    renderBoard(makeBoard([makeCard({ description: undefined })]));
    const titleBtn = screen.getByRole("button", { name: "Add OAuth login" });
    expect(titleBtn).not.toHaveAttribute("aria-expanded");
  });

  it("opens Card actions menu with single-click Move to column targets and moves the card", async () => {
    const user = userEvent.setup();
    const { onMoveCard } = renderBoard();

    const trigger = screen.getByRole("button", { name: "Card actions" });
    expect(trigger).toHaveAttribute("aria-haspopup", "menu");
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    await user.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");

    const menu = screen.getByRole("menu", { name: "Card actions" });
    expect(within(menu).getByText("Move to")).toBeInTheDocument();
    // Current column ("Todo") is excluded; other columns are listed as menu items
    expect(within(menu).queryByRole("menuitem", { name: "Todo" })).not.toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Doing" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Review" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitem", { name: "Done" })).toBeInTheDocument();

    await user.click(within(menu).getByRole("menuitem", { name: "Doing" }));
    expect(onMoveCard).toHaveBeenCalledWith("card-1", "doing");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
  });

  it("supports keyboard navigation in Card actions menu and returns focus on Escape", async () => {
    const user = userEvent.setup();
    const { onMoveCard } = renderBoard();

    const trigger = screen.getByRole("button", { name: "Card actions" });
    trigger.focus();
    await user.keyboard("{ArrowDown}");

    const menu = screen.getByRole("menu", { name: "Card actions" });
    const items = within(menu).getAllByRole("menuitem");
    expect(items[0]).toHaveFocus();

    // Navigate down to "Doing" (Plan & run -> Ask agent -> Doing)
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(within(menu).getByRole("menuitem", { name: "Doing" })).toHaveFocus();

    // Jump to End ("Delete") and back to Home ("Plan & run")
    await user.keyboard("{End}");
    expect(within(menu).getByRole("menuitem", { name: "Delete" })).toHaveFocus();
    await user.keyboard("{Home}");
    expect(items[0]).toHaveFocus();

    // Escape closes the menu and restores focus to the trigger button
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();

    // Reopen and activate a Move to item via keyboard Enter
    await user.keyboard("{Enter}");
    const reopened = screen.getByRole("menu", { name: "Card actions" });
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{Enter}");
    expect(onMoveCard).toHaveBeenCalledWith("card-1", "review");
    expect(reopened).not.toBeInTheDocument();
  });
});
