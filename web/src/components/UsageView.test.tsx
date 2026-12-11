import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, fireEvent, waitFor, act } from "@testing-library/react";
import { UsageView } from "./UsageView";
import * as api from "../lib/api";

const FIXTURE: api.UsageData = {
  summary: {
    total_tokens: 1_485_600,
    input_tokens: 1_045_200,
    output_tokens: 148_400,
    cached_input_tokens: 292_000,
    cache_hit_rate: 0.218,
    input_cost_usd: 3.14,
    output_cost_usd: 2.22,
    cached_cost_usd: 0.12,
    total_cost_usd: 5.48,
    total_runs: 12,
    active_providers: 2,
    active_models: 2,
  },
  models: [
    {
      model: "claude-sonnet-4",
      provider: "claude-code",
      input_tokens: 900_000,
      output_tokens: 120_000,
      cached_input_tokens: 200_000,
      cache_hit_rate: 0.18,
      cost_usd: 4.2,
      cost_per_million_input: 3,
      cost_per_million_output: 15,
      runs_count: 9,
    },
    {
      model: "deepseek-v3",
      provider: "opencode",
      input_tokens: 145_200,
      output_tokens: 28_400,
      cached_input_tokens: 92_000,
      cache_hit_rate: 0.38,
      cost_usd: 1.28,
      cost_per_million_input: 0.14,
      cost_per_million_output: 0.28,
      runs_count: 3,
    },
  ],
  providers: [
    {
      provider: "claude-code",
      label: "Claude Code",
      input_tokens: 900_000,
      output_tokens: 120_000,
      cached_input_tokens: 200_000,
      cost_usd: 4.2,
      runs_count: 9,
      status: "ready",
    },
    {
      provider: "opencode",
      label: "OpenCode",
      input_tokens: 145_200,
      output_tokens: 28_400,
      cached_input_tokens: 92_000,
      cost_usd: 1.28,
      runs_count: 3,
      status: "sign_in_required",
    },
  ],
  daily: [
    {
      date: "2026-12-10",
      tokens: 820_000,
      input_tokens: 600_000,
      output_tokens: 70_000,
      cached_input_tokens: 150_000,
      cost_usd: 3.1,
    },
    {
      date: "2026-12-11",
      tokens: 665_600,
      input_tokens: 445_200,
      output_tokens: 78_400,
      cached_input_tokens: 142_000,
      cost_usd: 2.38,
    },
  ],
  limits: [
    {
      provider: "claude-code",
      label: "Claude Code",
      source: "api",
      plan: "Max",
      status: "ready",
      windows: [
        {
          kind: "session",
          label: "Session",
          used_percent: 42,
          resets_at: new Date(Date.now() + 2 * 3600_000).toISOString(),
        },
        {
          kind: "weekly",
          label: "Weekly",
          used_percent: 63,
          resets_at: new Date(Date.now() + 3 * 86400_000).toISOString(),
        },
      ],
    },
    {
      provider: "opencode",
      label: "OpenCode",
      source: "none",
      status: "sign_in_required",
      windows: [],
      note: "Connect this agent to include it in usage.",
    },
  ],
};

function mockUsage(data: api.UsageData = FIXTURE) {
  return vi.spyOn(api, "fetchUsage").mockResolvedValue(data);
}

describe("UsageView", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it("renders provider quota meters, plan, and reset times", async () => {
    mockUsage();
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.getByRole("heading", { name: "Usage" })).toBeInTheDocument();
    expect(screen.getByText("Claude Code")).toBeInTheDocument();
    expect(screen.getByText("Max")).toBeInTheDocument();
    expect(screen.getByText("Session")).toBeInTheDocument();
    expect(screen.getByText("42%")).toBeInTheDocument();
    expect(screen.getByText("Weekly")).toBeInTheDocument();
    expect(screen.getByText("63%")).toBeInTheDocument();
    expect(screen.getAllByText(/resets in/i).length).toBeGreaterThan(0);
  });

  it("shows an honest note and Connect action instead of a fake bar", async () => {
    mockUsage();
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.getByText("Connect this agent to include it in usage.")).toBeInTheDocument();
    expect(screen.getByText("Sign-in needed")).toBeInTheDocument();
    // Only the two real Claude windows draw bars; a blocked provider never does.
    expect(document.querySelectorAll(".usage-bar")).toHaveLength(2);

    const connect = screen.getAllByRole("button", { name: "Connect" })[0];
    const listener = vi.fn();
    window.addEventListener("bark-command", listener as EventListener);
    await act(async () => {
      fireEvent.click(connect);
    });
    window.removeEventListener("bark-command", listener as EventListener);
    expect(listener).toHaveBeenCalledTimes(1);
    expect((listener.mock.calls[0][0] as CustomEvent).detail).toBe("settings-providers");
  });

  it("renders summary stats and local cost next to provider usage", async () => {
    mockUsage();
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.getByText("Estimated cost")).toBeInTheDocument();
    expect(screen.getByText("$5.48")).toBeInTheDocument();
    expect(screen.getByText("1.5M")).toBeInTheDocument();
    expect(screen.getByText(/292K cached reads/)).toBeInTheDocument();
    expect(screen.getByText(/9 runs/)).toBeInTheDocument();
  });

  it("switches the window filter and refetches", async () => {
    const spy = mockUsage();
    await act(async () => {
      render(<UsageView />);
    });

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "7d" }));
    });

    await waitFor(() => expect(spy).toHaveBeenCalledWith("7d"));
  });

  it("refetches when refresh is pressed", async () => {
    const spy = mockUsage();
    await act(async () => {
      render(<UsageView />);
    });
    const before = spy.mock.calls.length;

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Refresh usage" }));
    });

    await waitFor(() => expect(spy.mock.calls.length).toBeGreaterThan(before));
  });

  it("filters the model table via search", async () => {
    mockUsage();
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.getByText("claude-sonnet-4")).toBeInTheDocument();
    expect(screen.getByText("deepseek-v3")).toBeInTheDocument();

    await act(async () => {
      fireEvent.change(screen.getByPlaceholderText(/Filter models or providers…/i), {
        target: { value: "deepseek" },
      });
    });

    expect(screen.getByText("deepseek-v3")).toBeInTheDocument();
    expect(screen.queryByText("claude-sonnet-4")).not.toBeInTheDocument();
  });

  it("hides agents that are not installed and says how many", async () => {
    mockUsage({
      ...FIXTURE,
      limits: [
        ...FIXTURE.limits,
        {
          provider: "cursor",
          label: "Cursor",
          source: "none",
          status: "not_installed",
          windows: [],
          note: "Connect this agent to include it in usage.",
        },
      ],
    });
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.queryByText("Cursor")).not.toBeInTheDocument();
    expect(screen.getByText(/1 other agent is not installed/i)).toBeInTheDocument();
  });

  it("shows an honest empty state when no runs exist", async () => {
    mockUsage({
      ...FIXTURE,
      summary: { ...FIXTURE.summary, total_tokens: 0, total_runs: 0, active_providers: 0, active_models: 0 },
      models: [],
      providers: [],
      daily: [],
    });
    await act(async () => {
      render(<UsageView />);
    });

    expect(screen.getByText("No runs in this window.")).toBeInTheDocument();
    expect(screen.queryByText("claude-sonnet-4")).not.toBeInTheDocument();
    // Quota still renders: it comes from the provider, not from local runs.
    expect(screen.getByText("Session")).toBeInTheDocument();
  });
});
