import { describe, it, expect, vi, beforeEach, afterEach } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { GlobalStatusBar } from "./GlobalStatusBar";
import * as api from "../lib/api";

vi.mock("../lib/api", () => ({
  ping: vi.fn().mockResolvedValue({ status: "ok" }),
  fetchGitStatus: vi.fn().mockResolvedValue({ branch: "feature/auth", clean: true }),
  fetchWorktrees: vi.fn().mockResolvedValue([{ path: "/wt/1" }, { path: "/wt/2" }]),
  connectWs: vi.fn().mockReturnValue(() => {}),
}));

const sampleProject = {
  root: "/test",
  name: "test",
  board_dir: "/test/.board",
  boards: ["dev"],
  is_git: true,
  verification_command: "npm test",
} as any;

function setDocumentHidden(hidden: boolean) {
  Object.defineProperty(document, "hidden", {
    configurable: true,
    get: () => hidden,
  });
}

describe("GlobalStatusBar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    setDocumentHidden(false);
    vi.mocked(api.ping).mockResolvedValue({ status: "ok" } as any);
    vi.mocked(api.fetchWorktrees).mockResolvedValue([{ path: "/wt/1" }, { path: "/wt/2" }] as any);
    vi.mocked(api.connectWs).mockReturnValue(() => {});
  });

  afterEach(() => {
    vi.useRealTimers();
    setDocumentHidden(false);
  });

  it("renders daemon port, worktrees, and acceptance gate info without branch indicator", async () => {
    render(<GlobalStatusBar project={sampleProject} />);

    expect(screen.getByText(/daemon:/i)).toBeInTheDocument();
    expect(screen.queryByText(/branch:/i)).not.toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText(/worktrees: 2 active/i)).toBeInTheDocument();
      expect(screen.getByText(/acceptance gate: passing \(npm test\)/i)).toBeInTheDocument();
    });
  });

  it("pauses refreshes while document.hidden is true and refreshes when visibility returns", async () => {
    vi.useFakeTimers();
    let wsCallback: (() => void) | null = null;
    vi.mocked(api.connectWs).mockImplementation((cb) => {
      wsCallback = () => cb(1);
      return () => {};
    });

    setDocumentHidden(true);
    render(<GlobalStatusBar project={sampleProject} />);

    // Initial mount while hidden must not fire background requests.
    await act(async () => {
      await Promise.resolve();
    });
    expect(api.ping).not.toHaveBeenCalled();
    expect(api.fetchWorktrees).not.toHaveBeenCalled();

    // Interval ticks and event broadcasts while hidden must send zero requests.
    await act(async () => {
      wsCallback?.();
      window.dispatchEvent(new Event("bark-threads-changed"));
      vi.advanceTimersByTime(60_000);
      await Promise.resolve();
    });
    expect(api.ping).not.toHaveBeenCalled();
    expect(api.fetchWorktrees).not.toHaveBeenCalled();

    // Returning to the tab triggers an immediate ping + worktree refresh.
    setDocumentHidden(false);
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await Promise.resolve();
    });
    expect(api.ping).toHaveBeenCalledTimes(1);
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);

    // Hiding the tab again pauses further interval polling and events.
    setDocumentHidden(true);
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      wsCallback?.();
      window.dispatchEvent(new Event("bark-threads-changed"));
      vi.advanceTimersByTime(60_000);
      await Promise.resolve();
    });
    expect(api.ping).toHaveBeenCalledTimes(1);
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);
  });

  it("coalesces bursts of WS reload and bark-threads-changed events into one debounced fetchWorktrees call and runs ping/fetchWorktrees independently", async () => {
    vi.useFakeTimers();
    let wsCallback: (() => void) | null = null;
    vi.mocked(api.connectWs).mockImplementation((cb) => {
      wsCallback = () => cb(1);
      return () => {};
    });

    // Keep ping() pending to prove fetchWorktrees() does not wait for ping().
    let resolvePing!: (value: any) => void;
    vi.mocked(api.ping).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolvePing = resolve;
        })
    );

    render(<GlobalStatusBar project={sampleProject} />);

    // Even before ping resolves, fetchWorktrees has already been invoked independently.
    expect(api.ping).toHaveBeenCalledTimes(1);
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);

    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText(/worktrees: 2 active/i)).toBeInTheDocument();

    // Resolve initial ping.
    await act(async () => {
      resolvePing({ status: "ok" });
      await Promise.resolve();
    });

    // Fire a rapid burst of WS reload and bark-threads-changed events.
    vi.mocked(api.fetchWorktrees).mockResolvedValue([
      { path: "/wt/1" },
      { path: "/wt/2" },
      { path: "/wt/3" },
    ] as any);

    await act(async () => {
      for (let i = 0; i < 5; i++) {
        wsCallback?.();
        window.dispatchEvent(new Event("bark-threads-changed"));
        vi.advanceTimersByTime(100);
      }
      await Promise.resolve();
    });

    // Still within debounce/cooldown window -> no extra fetch yet.
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);

    // Advance past cooldown window -> exactly one coalesced worktree refresh, zero extra pings.
    await act(async () => {
      vi.advanceTimersByTime(2_500);
      await Promise.resolve();
    });

    expect(api.fetchWorktrees).toHaveBeenCalledTimes(2);
    expect(api.ping).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/worktrees: 3 active/i)).toBeInTheDocument();
  });

  it("deduplicates overlapping in-flight worktree fetches", async () => {
    vi.useFakeTimers();
    let resolveWorktrees!: (value: any) => void;
    vi.mocked(api.fetchWorktrees).mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveWorktrees = resolve;
        })
    );

    render(<GlobalStatusBar project={sampleProject} />);
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);

    // Advance past a full poll interval while the first fetchWorktrees is still in flight.
    await act(async () => {
      vi.advanceTimersByTime(20_000);
      await Promise.resolve();
    });
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(1);

    // Once resolved, the next interval can fetch again.
    await act(async () => {
      resolveWorktrees([{ path: "/wt/1" }]);
      await Promise.resolve();
    });
    await act(async () => {
      vi.advanceTimersByTime(20_000);
      await Promise.resolve();
    });
    expect(api.fetchWorktrees).toHaveBeenCalledTimes(2);
  });
});
