import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CommandPalette } from "./CommandPalette";

const { fetchThreads } = vi.hoisted(() => ({ fetchThreads: vi.fn() }));
vi.mock("../lib/api", () => ({ fetchThreads }));

const threads = [
  {
    id: "t1",
    title: "Create ping uptime endpoint",
    status_group: "running",
    event_count: 3,
    updated_at: new Date().toISOString(),
    column: "doing",
  },
  {
    id: "t2",
    title: "History logging",
    status_group: "settled",
    event_count: 1,
    updated_at: new Date().toISOString(),
    column: "done",
  },
];

function renderPalette(onClose = vi.fn()) {
  render(
    <CommandPalette
      board={null}
      onClose={onClose}
      onNavigate={vi.fn()}
      onAddCard={vi.fn()}
      onEditCard={vi.fn()}
      onCustomize={vi.fn()}
      onCommand={vi.fn()}
    />
  );
  return onClose;
}

describe("CommandPalette", () => {
  beforeEach(() => {
    window.location.hash = "";
    fetchThreads.mockResolvedValue(threads);
  });

  it("lists recent threads alongside commands, each with one inline description", async () => {
    renderPalette();

    expect(await screen.findByText("Create ping uptime endpoint")).toBeInTheDocument();
    expect(screen.getByText("History logging")).toBeInTheDocument();
    expect(screen.getByText("New thread")).toBeInTheDocument();
    expect(screen.getByText("Pick a project, then start a thread")).toBeInTheDocument();
    // No group headings: the list is flat, like the reference.
    expect(screen.queryByText("Threads")).not.toBeInTheDocument();
    expect(screen.queryByText("Commands")).not.toBeInTheDocument();
  });

  it("filters threads and opens the highlighted one with Enter", async () => {
    const user = userEvent.setup();
    const onClose = renderPalette();
    await screen.findByText("Create ping uptime endpoint");

    await user.type(screen.getByRole("combobox"), "ping");
    await waitFor(() =>
      expect(screen.queryByText("History logging")).not.toBeInTheDocument()
    );

    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/chat?thread=t1");
  });

  it("moves the highlight with the arrow keys", async () => {
    const user = userEvent.setup();
    renderPalette();
    await screen.findByText("Create ping uptime endpoint");

    await user.keyboard("{ArrowDown}");
    const rows = screen.getAllByRole("option");
    expect(rows[1]).toHaveAttribute("aria-selected", "true");
  });

  it("shows an empty state and closes on Escape", async () => {
    const user = userEvent.setup();
    const onClose = renderPalette();
    await screen.findByText("Create ping uptime endpoint");

    await user.type(screen.getByRole("combobox"), "zzzz");
    expect(screen.getByText(/No matches for/)).toBeInTheDocument();
    expect(screen.getByText("0 results")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalled();
  });

  it("supports fuzzy and multi-token search for operator orchestration and receipt actions", async () => {
    const user = userEvent.setup();
    const onClose = renderPalette();
    await screen.findByText("Create ping uptime endpoint");

    await user.type(screen.getByRole("combobox"), "orch dag");
    expect(await screen.findByText("Open orchestration DAG & timeline")).toBeInTheDocument();

    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/agents?tool=orchestra");
  });

  it("renders visible shortcut hints and updates aria-activedescendant on Home/End navigation", async () => {
    const user = userEvent.setup();
    renderPalette();
    await screen.findByText("Create ping uptime endpoint");

    const combobox = screen.getByRole("combobox");
    expect(combobox).toHaveAttribute("aria-activedescendant", "command-palette-row-0");

    // Shortcut hints are visible for commands and operator actions.
    expect(document.querySelectorAll("kbd").length).toBeGreaterThan(0);

    await user.keyboard("{End}");
    const options = screen.getAllByRole("option");
    expect(options[options.length - 1]).toHaveAttribute("aria-selected", "true");
    expect(combobox).toHaveAttribute(
      "aria-activedescendant",
      `command-palette-row-${options.length - 1}`,
    );

    await user.keyboard("{Home}");
    expect(options[0]).toHaveAttribute("aria-selected", "true");
    expect(combobox).toHaveAttribute("aria-activedescendant", "command-palette-row-0");
  });

  it("searches board cards and opens receipts evidence view via keyboard", async () => {
    const user = userEvent.setup();
    const onEditCard = vi.fn();
    const onClose = vi.fn();
    render(
      <CommandPalette
        board={{
          title: "Dev",
          columns: [{ id: "todo", name: "To Do" }],
          cards: [
            {
              id: "c1",
              title: "Harden OAuth callback",
              column: "todo",
              priority: "high",
              labels: ["security"],
            } as any,
          ],
        }}
        onClose={onClose}
        onNavigate={vi.fn()}
        onAddCard={vi.fn()}
        onEditCard={onEditCard}
        onCustomize={vi.fn()}
        onCommand={vi.fn()}
      />,
    );
    await screen.findByText("Create ping uptime endpoint");

    await user.type(screen.getByRole("combobox"), "oauth");
    expect(await screen.findByText("Harden OAuth callback")).toBeInTheDocument();
    await user.keyboard("{Enter}");
    expect(onEditCard).toHaveBeenCalledWith(expect.objectContaining({ id: "c1" }));
    expect(onClose).toHaveBeenCalled();
  });
});
