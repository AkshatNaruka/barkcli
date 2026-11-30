import React from "react";
import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ThreadList } from "./ThreadList";
import type { ThreadSummary } from "../lib/types";
import * as api from "../lib/api";

const mockThreads: ThreadSummary[] = [
  {
    id: "thread-1",
    title: "Auth bugfix",
    project_name: "barkcli",
    project_root: "/Users/dev/barkcli",
    status_group: "needs_you",
    column: "review",
    updated_at: new Date().toISOString(),
    backend: "opencode",
    pinned: false,
  } as ThreadSummary,
  {
    id: "thread-2",
    title: "Database schema migration",
    project_name: "ses",
    project_root: "/Users/dev/ses",
    status_group: "running",
    column: "doing",
    updated_at: new Date().toISOString(),
    backend: "codex",
    pinned: true,
  } as ThreadSummary,
  {
    id: "thread-3",
    title: "Frontend refactoring",
    project_name: "barkcli",
    project_root: "/Users/dev/barkcli",
    status_group: "settled",
    column: "done",
    updated_at: new Date().toISOString(),
    backend: "claude-code",
    pinned: false,
  } as ThreadSummary,
];

vi.mock("../lib/api", () => ({
  fetchThreads: vi.fn(async () => mockThreads),
  deleteThread: vi.fn(async () => ({ ok: true })),
  updateThread: vi.fn(async () => ({ ok: true })),
  fetchProjects: vi.fn(async () => []),
  connectWs: () => () => {},
}));

vi.mock("../lib/hashnav", () => ({
  navigate: vi.fn(),
  routeHash: vi.fn((state: { route: string; thread?: string; pending?: string }) =>
    `#/${state.route}${state.thread ? `?thread=${state.thread}` : ""}${state.pending ? `?pending=${state.pending}` : ""}`
  ),
  useRouteState: () => ({ route: "chat", thread: "thread-1" }),
}));

const switchProject = vi.fn(
  async (path: string, _target?: string, _hash?: string) => ({ path, name: "ses" })
);
vi.mock("../lib/desktop", () => ({
  isDesktop: () => true,
  switchProject: (path: string, target?: string, hash?: string) => switchProject(path, target, hash),
  projectDisplayName: (name?: string | null) => name || "project",
  projectFavicon: async () => null,
  recentProjects: () => [],
}));

describe("ThreadList Management & Project Grouping", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.clearAllMocks();
  });

  it("streams threads from every project and keeps settled work collapsed", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" projectRoot="/Users/dev/barkcli" />);
    await screen.findByText("Auth bugfix");

    // Flat stream: each row carries its own project badge, no group headers.
    expect(screen.getByText("Database schema migration")).toBeInTheDocument();
    expect(screen.getAllByText("barkcli").length).toBeGreaterThan(0);
    expect(screen.getAllByText("ses").length).toBeGreaterThan(0);

    // Done threads live under Settled, collapsed until asked for.
    expect(screen.queryByText("Frontend refactoring")).not.toBeInTheDocument();
    await user.click(screen.getAllByRole("button", { name: /^Settled/ })[0]);
    expect(screen.getByText("Frontend refactoring")).toBeInTheDocument();
  });

  it("opens project sources modal when clicking Add project button in header", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" projectRoot="/Users/dev/barkcli" />);
    await screen.findByText("Auth bugfix");

    // Click Add project icon in header
    const addProjectBtn = screen.getByTitle("Add project / Sources");
    await user.click(addProjectBtn);

    // Sources modal appears
    expect(screen.getByText("New project")).toBeInTheDocument();
    expect(screen.getByText("Local folder")).toBeInTheDocument();
  });

  it("allows selecting multiple threads and shows bulk delete confirmation", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" projectRoot="/Users/dev/barkcli" />);
    await screen.findByText("Auth bugfix");

    // Toggle multi-select mode from toolbar near search
    const selectToggleBtn = screen.getByTitle("Select multiple threads");
    await user.click(selectToggleBtn);

    expect(screen.getByText(/0 of 3 selected/i)).toBeInTheDocument();

    // Select all
    const selectAllBtn = screen.getByRole("button", { name: /select all/i });
    await user.click(selectAllBtn);

    // Threads from another project are not selectable: writes must run in
    // the project that owns them.
    expect(screen.getByText(/2 of 3 selected/i)).toBeInTheDocument();

    const deleteBtn = screen.getByRole("button", { name: /delete \(2\)/i });
    await user.click(deleteBtn);

    expect(screen.getByText(/Delete 2 Threads\?/i)).toBeInTheDocument();

    const confirmBtn = screen.getByRole("button", { name: /delete 2 threads/i });
    await user.click(confirmBtn);

    await waitFor(() => {
      expect(api.deleteThread).toHaveBeenCalledTimes(2);
    });
  });

  it("hands a thread from another project through the landing hash", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" projectRoot="/Users/dev/barkcli" />);
    await screen.findByText("Database schema migration");

    await user.click(screen.getByText("Database schema migration"));

    // The switch lands on a different sidecar origin, so the thread id must
    // travel in the URL hash rather than sessionStorage.
    await waitFor(() => {
      expect(switchProject).toHaveBeenCalledWith(
        "/Users/dev/ses",
        "chat",
        "#/chat?thread=thread-2"
      );
    });
    expect(window.sessionStorage.getItem("bark:thread")).toBeNull();
  });

  it("toggles pin status when clicking the pin button", async () => {
    const user = userEvent.setup();
    render(<ThreadList boardName="dev" projectRoot="/Users/dev/barkcli" />);
    await screen.findByText("Auth bugfix");

    const row = screen.getByText("Auth bugfix").closest(".thread-list-row-wrap")!;
    const pinBtn = row.querySelector('button[title="Pin thread"]') as HTMLButtonElement;
    await user.click(pinBtn);

    expect(api.updateThread).toHaveBeenCalledWith("thread-1", {
      board: "dev",
      pinned: true,
    });
  });
});
