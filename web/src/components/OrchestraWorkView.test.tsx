import type { ReactNode } from "react";
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { OrchestraWorkView } from "./OrchestraWorkView";
import type { OrchestraSnapshot, ProductPlan } from "../lib/types";

const wsState = vi.hoisted(() => ({
  listeners: new Set<(version: number) => void>(),
}));

const api = vi.hoisted(() => ({
  approveOrchestraPlan: vi.fn(),
  approveRun: vi.fn(),
  answerOrchestraQuestion: vi.fn(),
  assignOrchestraTask: vi.fn(),
  cancelOrchestraPlan: vi.fn(),
  cardPlanAndRun: vi.fn(),
  connectWs: vi.fn((cb: (version: number) => void) => {
    wsState.listeners.add(cb);
    return () => {
      wsState.listeners.delete(cb);
    };
  }),
  createOrchestraPlan: vi.fn(),
  dispatchOrchestraPlan: vi.fn(),
  fetchOrchestra: vi.fn(),
  fetchOrchestraAssignments: vi.fn(),
  mergeRun: vi.fn(),
  retryOrchestraTask: vi.fn(),
}));

vi.mock("../lib/api", () => api);

vi.mock("@xyflow/react", () => ({
  ReactFlow: ({ children }: { children?: ReactNode }) => (
    <div data-testid="workflow-canvas">{children}</div>
  ),
  Background: () => null,
  BackgroundVariant: { Dots: "dots" },
  Controls: () => null,
  MiniMap: () => null,
  Handle: () => null,
  Position: { Left: "left", Right: "right" },
  MarkerType: { ArrowClosed: "arrowclosed" },
}));

function plan(overrides: Partial<ProductPlan> = {}): ProductPlan {
  return {
    id: "plan-1",
    board_name: "dev",
    parent_card_id: "card-1",
    parent_thread_id: "",
    title: "Ship OAuth login",
    summary: "Wire the redirect round-trip and land it behind a test gate.",
    assumptions: [],
    questions: [],
    acceptance_criteria: ["Login round-trip passes e2e"],
    tasks: [
      {
        id: "t1",
        title: "Build authorize endpoint",
        role: "builder",
        description: "",
        acceptance_criteria: [],
        files: [],
        depends_on: [],
        estimate: "2h",
        priority: "high",
        labels: [],
        status: "merged",
        previous_run_ids: [],
        gate_passed: true,
      },
      {
        id: "t2",
        title: "Add session cookie write",
        role: "builder",
        description: "",
        acceptance_criteria: [],
        files: [],
        depends_on: ["t1"],
        estimate: "1h",
        priority: "high",
        labels: [],
        status: "running",
        previous_run_ids: [],
        gate_passed: false,
      },
    ],
    risks: ["Cookie flags differ per browser"],
    recommended_team: ["builder"],
    first_slice: "t1",
    status: "awaiting_approval",
    source: "card",
    created_at: "2026-11-17T00:00:00Z",
    updated_at: "2026-11-17T00:00:00Z",
    ...overrides,
  };
}

function snapshot(plans: ProductPlan[]): OrchestraSnapshot {
  return {
    board_name: "dev",
    plans,
    team: [],
    capacity: {
      max_parallel: 2,
      active_tasks: 1,
      available_slots: 1,
      active_agents: 1,
      team_size: 1,
    },
    merge_train: [],
    pending_approvals: [],
    roles: [],
  };
}

describe("OrchestraWorkView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    wsState.listeners.clear();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
    api.fetchOrchestra.mockResolvedValue(snapshot([plan()]));
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  it("shows the plan as a workflow graph by default", async () => {
    render(<OrchestraWorkView boardName="dev" board={null} />);

    expect(await screen.findByText("Ship OAuth login")).toBeInTheDocument();
    expect(await screen.findByTestId("workflow-canvas")).toBeInTheDocument();

    const group = screen.getByRole("group", { name: "Plan view" });
    expect(screen.getByRole("button", { name: "Workflow" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(group).toContainElement(screen.getByRole("button", { name: "List" }));
  });

  it("switches to the dense step list and keeps the graph out of the DOM", async () => {
    render(<OrchestraWorkView boardName="dev" board={null} />);
    await screen.findByTestId("workflow-canvas");

    await userEvent.click(screen.getByRole("button", { name: "List" }));

    expect(screen.queryByTestId("workflow-canvas")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "List" })).toHaveAttribute(
      "aria-pressed",
      "true"
    );
    expect(screen.getByText("Build authorize endpoint")).toBeInTheDocument();
  });

  it("reads the dependency order to screen readers", async () => {
    render(<OrchestraWorkView boardName="dev" board={null} />);
    await screen.findByTestId("workflow-canvas");

    const summary = document.querySelector(".sr-only");
    expect(summary?.textContent).toContain("Build authorize endpoint: Merged, no dependencies");
    expect(summary?.textContent).toContain("Add session cookie write: Running, after t1");
  });

  it("aborts in-flight fetchOrchestra on unmount and prevents post-unmount state updates", async () => {
    let capturedSignal: AbortSignal | undefined;
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});

    api.fetchOrchestra.mockImplementation((_advance?: boolean, signal?: AbortSignal) => {
      capturedSignal = signal;
      return new Promise((_resolve, reject) => {
        signal?.addEventListener("abort", () => {
          reject(new DOMException("Aborted", "AbortError"));
        });
      });
    });

    const { unmount } = render(<OrchestraWorkView boardName="dev" board={null} />);
    expect(capturedSignal).toBeDefined();
    expect(capturedSignal?.aborted).toBe(false);

    unmount();
    await act(async () => {
      await Promise.resolve();
    });

    expect(capturedSignal?.aborted).toBe(true);
    expect(errorSpy).not.toHaveBeenCalled();
  });

  it("does not schedule overlapping fetchOrchestra requests while a previous fetch is pending (>2.5s)", async () => {
    vi.useFakeTimers();
    let resolveSecond!: (value: OrchestraSnapshot) => void;
    let callCount = 0;

    api.fetchOrchestra.mockImplementation(() => {
      callCount += 1;
      if (callCount === 1) {
        return Promise.resolve(snapshot([plan({ status: "running" })]));
      }
      return new Promise<OrchestraSnapshot>((resolve) => {
        resolveSecond = resolve;
      });
    });

    render(<OrchestraWorkView boardName="dev" board={null} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(1);

    // First active poll starts after 2500ms.
    await act(async () => {
      vi.advanceTimersByTime(2500);
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);
    expect(api.fetchOrchestra).toHaveBeenLastCalledWith(true, expect.any(AbortSignal));

    // Advance 10s while the second request is still pending + emit WS reload: must NOT overlap.
    await act(async () => {
      vi.advanceTimersByTime(10_000);
      wsState.listeners.forEach((cb) => cb(2));
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);

    // Resolve second request; third request should only fire 2500ms after completion.
    await act(async () => {
      resolveSecond(snapshot([plan({ status: "running" })]));
      await Promise.resolve();
      await Promise.resolve();
    });

    await act(async () => {
      vi.advanceTimersByTime(2499);
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(3);
  });

  it("pauses OrchestraWorkView polling in Live attempts mode, aborts stale requests, and sends 0 hidden-tab requests over 60s", async () => {
    vi.useFakeTimers();
    let pendingSignal: AbortSignal | undefined;
    let orchestraCalls = 0;

    api.fetchOrchestra.mockImplementation((_advance?: boolean, signal?: AbortSignal) => {
      orchestraCalls += 1;
      if (orchestraCalls === 1) {
        return Promise.resolve(snapshot([plan({ status: "running" })]));
      }
      pendingSignal = signal;
      return new Promise((_resolve, reject) => {
        signal?.addEventListener("abort", () => {
          reject(new DOMException("Aborted", "AbortError"));
        });
      });
    });

    const fetchSpy = vi.spyOn(window, "fetch").mockImplementation(async () => ({
      ok: true,
      json: async () => ({ agents: [], tasks: [], sessions: [], status: "idle" }),
    }) as Response);

    render(<OrchestraWorkView boardName="dev" board={null} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(1);

    // Start an in-flight active poll, then switch to Live attempts mode.
    await act(async () => {
      vi.advanceTimersByTime(2500);
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);
    expect(pendingSignal?.aborted).toBe(false);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Live attempts" }));
      await Promise.resolve();
      await Promise.resolve();
    });

    // Switching to Live attempts aborted the stale OrchestraWorkView request.
    expect(pendingSignal?.aborted).toBe(true);
    // OrchestrateView ran its initial 4 fetches.
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    // Advance 10s in visible Live attempts mode: OrchestraWorkView must NOT poll at all.
    api.fetchOrchestra.mockClear();
    await act(async () => {
      vi.advanceTimersByTime(10_000);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(0);

    // Now hide the tab for 60 seconds in Live attempts mode:
    // Both OrchestraWorkView and OrchestrateView must send 0 requests (down from 84/min).
    api.fetchOrchestra.mockClear();
    fetchSpy.mockClear();
    await act(async () => {
      Object.defineProperty(document, "visibilityState", {
        configurable: true,
        value: "hidden",
      });
      document.dispatchEvent(new Event("visibilitychange"));
      vi.advanceTimersByTime(30_000);
      wsState.listeners.forEach((cb) => cb(99));
      vi.advanceTimersByTime(30_000);
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(0);
    expect(fetchSpy).toHaveBeenCalledTimes(0);
  });

  it("refreshes on connectWs reload when visible in Team work mode and stays silent when hidden", async () => {
    vi.useFakeTimers();
    api.fetchOrchestra.mockResolvedValue(snapshot([plan({ status: "awaiting_approval" })]));

    render(<OrchestraWorkView boardName="dev" board={null} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(1);

    // Visible WS reload triggers a refresh.
    await act(async () => {
      wsState.listeners.forEach((cb) => cb(2));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);

    // Hidden WS reload stays silent.
    await act(async () => {
      Object.defineProperty(document, "visibilityState", {
        configurable: true,
        value: "hidden",
      });
      document.dispatchEvent(new Event("visibilitychange"));
      wsState.listeners.forEach((cb) => cb(3));
      await Promise.resolve();
    });
    expect(api.fetchOrchestra).toHaveBeenCalledTimes(2);
  });
});
