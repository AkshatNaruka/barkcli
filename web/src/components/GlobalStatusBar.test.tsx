import { describe, it, expect, vi, beforeEach } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { GlobalStatusBar } from "./GlobalStatusBar";
import { setWsHealth } from "../lib/wsHealth";

const apiMocks = vi.hoisted(() => ({
  ping: vi.fn().mockResolvedValue({ status: "ok" }),
  fetchGitStatus: vi.fn().mockResolvedValue({ branch: "feature/auth", clean: true }),
  fetchWorktrees: vi.fn().mockResolvedValue([{ path: "/wt/1" }, { path: "/wt/2" }]),
  connectWs: vi.fn().mockReturnValue(() => {}),
  fetchOrchestra: vi.fn().mockResolvedValue(null),
}));

vi.mock("../lib/api", () => apiMocks);

describe("GlobalStatusBar", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    apiMocks.ping.mockResolvedValue({ status: "ok" });
    apiMocks.fetchWorktrees.mockResolvedValue([{ path: "/wt/1" }, { path: "/wt/2" }]);
    apiMocks.fetchOrchestra.mockResolvedValue(null);
    setWsHealth("connected");
  });

  it("renders daemon port, worktrees, and acceptance gate info without branch indicator", async () => {
    render(
      <GlobalStatusBar
        project={
          {
            root: "/test",
            name: "test",
            board_dir: "/test/.board",
            boards: ["dev"],
            is_git: true,
            verification_command: "npm test",
          } as any
        }
      />
    );

    expect(screen.getByText(/daemon:/i)).toBeInTheDocument();
    expect(screen.queryByText(/branch:/i)).not.toBeInTheDocument();
    await waitFor(() => {
      expect(screen.getByText(/worktrees: 2 active/i)).toBeInTheDocument();
      expect(screen.getByText(/acceptance gate: passing \(npm test\)/i)).toBeInTheDocument();
    });
  });

  it("surfaces live WebSocket health transitions, active worker count, and gate fail state", async () => {
    apiMocks.fetchOrchestra.mockResolvedValue({
      board_name: "dev",
      capacity: { max_parallel: 3, active_tasks: 2, available_slots: 1, active_agents: 2, team_size: 3 },
      plans: [
        {
          id: "p1",
          status: "running",
          created_at: new Date(Date.now() - 45_000).toISOString(),
          updated_at: new Date(Date.now() - 45_000).toISOString(),
          tasks: [
            { id: "t1", status: "running", gate_passed: false },
            { id: "t2", status: "review", gate_passed: true },
            { id: "t3", status: "failed", gate_passed: false },
          ],
        },
      ],
    });

    render(
      <GlobalStatusBar
        project={
          {
            root: "/test",
            name: "test",
            board_dir: "/test/.board",
            boards: ["dev"],
            is_git: true,
            verification_command: "cargo test",
          } as any
        }
      />
    );

    await waitFor(() => {
      expect(screen.getByText("WS live")).toBeInTheDocument();
      expect(screen.getByText("2/3 workers")).toBeInTheDocument();
      expect(screen.getByText("1 review")).toBeInTheDocument();
      expect(screen.getByText("1 failed")).toBeInTheDocument();
      expect(screen.getByText("1/2")).toBeInTheDocument();
      expect(screen.getByText(/acceptance gate: failing \(cargo test\)/i)).toBeInTheDocument();
    });

    act(() => {
      setWsHealth("reconnecting");
    });
    expect(screen.getByText("WS reconnecting")).toBeInTheDocument();

    act(() => {
      setWsHealth("disconnected");
    });
    expect(screen.getByText("WS offline")).toBeInTheDocument();
  });
});
