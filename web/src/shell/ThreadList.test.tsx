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

const fetchThreads = vi.fn(async (_signal?: AbortSignal) => threads);
const navigate = vi.fn();

vi.mock("../lib/api", () => ({
  fetchThreads: (_name?: string, signal?: AbortSignal) => fetchThreads(signal),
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
});

it("coalesces a burst and navigates to the refreshed thread", async () => {
  fetchThreads.mockClear();
  let release!: (items: ThreadSummary[]) => void;
  fetchThreads.mockImplementationOnce(() => new Promise(resolve => { release = resolve; }));
  render(<ThreadList boardName="dev" />);
  act(() => {
    for (let i = 0; i < 30; i++) window.dispatchEvent(new Event("bark-threads-changed"));
  });
  await act(async () => release([{ ...threads[0], title: "Outdated" }]));
  expect(fetchThreads).toHaveBeenCalledTimes(2);
  expect(screen.queryByText("Outdated")).not.toBeInTheDocument();
  fireEvent.click(await screen.findByText("History logging"));
  expect(navigate).toHaveBeenLastCalledWith("chat", { board: "dev", thread: "thread-2" });
});

it("aborts a hung fetch and runs the queued refresh", async () => {
  vi.useFakeTimers();
  try {
    fetchThreads.mockClear();
    fetchThreads.mockImplementationOnce(signal => new Promise(resolve => {
      signal!.addEventListener("abort", () => resolve([]));
    }));
    render(<ThreadList boardName="dev" />);
    await act(async () => {
      window.dispatchEvent(new Event("bark-threads-changed"));
      await vi.advanceTimersByTimeAsync(15000);
    });
    expect(fetchThreads).toHaveBeenCalledTimes(2);
    expect(screen.getByText("History logging")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it("keeps showing progress when every fetch overlaps another change", async () => {
  const releases: Array<(items: ThreadSummary[]) => void> = [];
  fetchThreads.mockImplementation(() => new Promise(resolve => releases.push(resolve)));
  try {
    render(<ThreadList boardName="dev" />);
    for (let i = 0; i < 4; i++) {
      await act(async () => {
        window.dispatchEvent(new Event("bark-threads-changed"));
        releases[i]([{ ...threads[0], title: "Version " + i }]);
      });
    }
    expect(screen.getByText("Version 3")).toBeInTheDocument();
    await act(async () => releases[4](threads));
    expect(screen.getByText("History logging")).toBeInTheDocument();
  } finally {
    fetchThreads.mockImplementation(async () => threads);
  }
});

it("protects the first queued thread while switching across same-name workspaces", async () => {
  const switches: Array<(result: null) => void> = [];
  const invoke = vi.fn((command: string) => command === "switch_project"
    ? new Promise(resolve => switches.push(resolve))
    : Promise.resolve(null));
  vi.stubGlobal("__TAURI__", { core: { invoke } });
  try {
    fetchThreads.mockResolvedValueOnce(threads.map((t, i) => ({
      ...t, project_root: "/root" + i + "/web", project_name: "web"
    })));
    render(<ThreadList boardName="dev" projectRoot="/here" />);
    fireEvent.click(await screen.findByText("Integration tests"));
    fireEvent.click(screen.getByText("History logging"));
    expect(switches).toHaveLength(1);
    expect(window.sessionStorage.getItem("bark:thread")).toBe("thread-1");
    await act(async () => switches[0](null));
    expect(window.sessionStorage.getItem("bark:thread")).toBeNull();
    fireEvent.click(screen.getByText("History logging"));
    expect(switches).toHaveLength(2);
    expect(window.sessionStorage.getItem("bark:thread")).toBe("thread-2");
    await act(async () => switches[1](null));
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "project_favicon")).toHaveLength(2);
  } finally {
    vi.unstubAllGlobals();
  }
});
