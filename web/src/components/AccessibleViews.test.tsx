import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { Board, Card } from "../lib/types";
import { ListView } from "./ListView";
import { TableView } from "./TableView";
import { CardForm } from "./CardForm";

vi.mock("../lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/api")>();
  return {
    ...actual,
    fetchProviders: vi.fn().mockResolvedValue([]),
    fetchRoles: vi.fn().mockResolvedValue([]),
  };
});

const sampleCard: Card = {
  id: "card-1",
  title: "Enforce accessible labels",
  description: "Add typed primitives",
  column: "todo",
  priority: "high",
  labels: ["a11y"],
  assignee: "agent-1",
  area: "frontend",
  effort: 3,
  pinned: false,
  attachments: [],
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  checklist: [{ text: "Audit controls", done: false }],
  acceptance_criteria: ["All controls have names"],
  links: [],
  comments: [],
};

const sampleBoard: Board = {
  title: "dev",
  columns: [
    { id: "todo", name: "To Do" },
    { id: "doing", name: "Doing" },
    { id: "done", name: "Done" },
  ],
  cards: [sampleCard],
};

describe("Refactored views accessible names", () => {
  it("exposes accessible names for column selector and delete icon button in ListView", async () => {
    const user = userEvent.setup();
    const onMoveCard = vi.fn();
    const onDeleteCard = vi.fn();
    render(
      <ListView
        board={sampleBoard}
        onEditCard={vi.fn()}
        onDeleteCard={onDeleteCard}
        onMoveCard={onMoveCard}
      />
    );

    const colSelect = screen.getByRole("combobox", {
      name: "Move card column for Enforce accessible labels",
    });
    await user.click(colSelect);
    await user.click(screen.getByRole("option", { name: "Doing" }));
    expect(onMoveCard).toHaveBeenCalledWith("card-1", "doing");

    const deleteBtn = screen.getByRole("button", {
      name: "Delete card Enforce accessible labels",
    });
    await user.click(deleteBtn);
    expect(onDeleteCard).toHaveBeenCalledWith("card-1");
  });

  it("exposes accessible names for filter selects and row column select in TableView", async () => {
    const user = userEvent.setup();
    const onMoveCard = vi.fn();
    render(
      <TableView
        board={sampleBoard}
        onEditCard={vi.fn()}
        onDeleteCard={vi.fn()}
        onMoveCard={onMoveCard}
      />
    );

    expect(screen.getByRole("combobox", { name: "Filter by area" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Filter by column" })).toBeInTheDocument();

    const rowSelect = screen.getByRole("combobox", {
      name: "Move card column for Enforce accessible labels",
    });
    await user.click(rowSelect);
    await user.click(screen.getByRole("option", { name: "Done" }));
    expect(onMoveCard).toHaveBeenCalledWith("card-1", "done");
  });

  it("exposes accessible labels for CardForm inputs, dropdowns, and icon buttons", () => {
    render(
      <CardForm
        card={sampleCard}
        columns={sampleBoard.columns}
        onSave={vi.fn()}
        onCancel={vi.fn()}
      />
    );

    expect(screen.getByLabelText("Card title")).toHaveValue("Enforce accessible labels");
    expect(screen.getByLabelText("Description")).toHaveValue("Add typed primitives");
    expect(screen.getByRole("combobox", { name: "Agent Backend" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Column" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Priority" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: 'Mark "Audit controls" complete' })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove checklist item Audit controls" })).toBeInTheDocument();
    expect(screen.getByLabelText("Add checklist item")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "Remove acceptance criterion All controls have names" })
    ).toBeInTheDocument();
    expect(screen.getByLabelText("Add acceptance criterion")).toBeInTheDocument();
  });
});
