import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ThreadList } from "./ThreadList";
import type { ThreadSummary } from "../lib/types";

const threads: ThreadSummary[] = [
  {
    id: "thread-1",
    title: "Integration tests",
    status_group: "needs_you",
    column: "review",
    updated_at: new Date().toISOString(),
    backend: "opencode",
    pinned: false,
  } as ThreadSummary,
  {
    id: "thread-2",
    title: "History logging",
    status_group: "running",
    column: "doing",
    updated_at: new Date().toISOString(),
    backend: "codex",
    pinned: true,
  } as ThreadSummary,
];

const fetchThreads = vi.fn(async () => threads);
const navigate = vi.fn();

vi.mock("../lib/api", () => ({
  fetchThreads: () => fetchThreads(),
  connectWs: () => () => {},
  deleteThread: vi.fn(async () => ({ ok: true })),
  updateThread: vi.fn(async () => ({ ok: true })),
  fetchProjects: vi.fn(async () => []),
}));

vi.mock("../lib/hashnav", () => ({
  navigate: (route: string, state?: Record<string, string>) => navigate(route, state),
  useRouteState: () => ({ route: "chat", thread: "thread-1" }),
}));

describe("ThreadList", () => {
  it("docks the threads and marks the current one", async () => {
    render(<ThreadList boardName="dev" />);
    expect(await screen.findByText("Integration tests")).toBeInTheDocument();
    const current = screen.getByText("Integration tests").closest("button");
    expect(current).toHaveAttribute("aria-current", "page");
    expect(screen.getByText("History logging")).toBeInTheDocument();
  });

  it("switches to a thread", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" />);
    await screen.findByText("History logging");

    await user.click(screen.getByText("History logging"));
    expect(navigate).toHaveBeenCalledWith("chat", { board: "dev", thread: "thread-2" });
  });

  it("filters the docked list", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" />);
    await screen.findByText("Integration tests");
    await user.type(screen.getByRole("textbox", { name: "Search threads" }), "history");
    await waitFor(() => expect(screen.queryByText("Integration tests") ).not.toBeInTheDocument());
    expect(screen.getByText("History logging")).toBeInTheDocument();
  });

  it("displays per-thread project badges and filters across projects", async () => {
    fetchThreads.mockResolvedValueOnce([
      {
        ...threads[0],
        project_name: "barkcli",
        project_root: "/Users/dev/barkcli",
        workspace_strategy: "root",
      },
      {
        ...threads[1],
        project_name: "acme-web",
        project_root: "/Users/dev/acme-web",
        workspace_strategy: "worktree",
      },
    ]);
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" />);
    expect(await screen.findByText("Integration tests")).toBeInTheDocument();
    expect(screen.getByText("worktree")).toBeInTheDocument();
    expect(screen.getAllByText("barkcli").length).toBeGreaterThan(0);
    await user.click(screen.getByRole("button", { name: "Filter by project" }));
    const filterGroup = screen.getByRole("menu", { name: "Filter threads by project" });
    expect(filterGroup).toBeInTheDocument();
    await user.click(screen.getByRole("menuitemradio", { name: "acme-web" }));
    await waitFor(() => expect(screen.queryByText("Integration tests")).not.toBeInTheDocument());
    expect(screen.getByText("History logging")).toBeInTheDocument();
  });

  it("renders drag to resize handle and handles resizing and reset", async () => {
    const onWidthChange = vi.fn();
    render(<ThreadList boardName="dev" width={340} onWidthChange={onWidthChange} />);
    await waitFor(() => expect(screen.getByText("Integration tests")).toBeInTheDocument());

    const resizer = screen.getByRole("separator", { name: "Sidebar width" });
    expect(resizer).toBeInTheDocument();
    expect(resizer).toHaveAttribute("aria-valuenow", "340");
    expect(resizer).toHaveAttribute("aria-valuemin", "240");
    expect(resizer).toHaveAttribute("aria-valuemax", "580");

    // Test keyboard resizing
    act(() => {
      fireEvent.keyDown(resizer, { key: "ArrowRight" });
    });
    expect(onWidthChange).toHaveBeenCalledWith(356);

    act(() => {
      fireEvent.keyDown(resizer, { key: "ArrowLeft" });
    });
    expect(onWidthChange).toHaveBeenCalledWith(324);

    // Test pointer drag
    resizer.setPointerCapture = vi.fn();
    resizer.releasePointerCapture = vi.fn();

    act(() => {
      fireEvent.pointerDown(resizer, { clientX: 340, pointerId: 1 });
      fireEvent.pointerMove(resizer, { clientX: 400, pointerId: 1 });
    });
    expect(onWidthChange).toHaveBeenCalledWith(400);

    act(() => {
      fireEvent.pointerUp(resizer, { pointerId: 1 });
    });

    // Test double click reset to default 340px
    act(() => {
      fireEvent.doubleClick(resizer);
    });
    expect(onWidthChange).toHaveBeenCalledWith(340);
  });

  it("wraps selection-mode checkboxes in native labels and toggles via keyboard Space", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" />);
    await screen.findByText("Integration tests");

    await user.click(screen.getByRole("button", { name: "Select multiple threads" }));

    const checkbox = screen.getByRole("checkbox", { name: /Integration tests/i });
    expect(checkbox).not.toBeChecked();
    expect(checkbox.closest("label")).not.toBeNull();
    expect(checkbox.closest("button")).toBeNull();

    checkbox.focus();
    await user.keyboard(" ");
    expect(checkbox).toBeChecked();

    await user.keyboard(" ");
    expect(checkbox).not.toBeChecked();
  });
});
