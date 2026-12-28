import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import { OrchestrateView } from "./OrchestrateView";

const apiMocks = vi.hoisted(() => {
  let wsListener: ((version: number) => void) | null = null;
  const wsCleanup = vi.fn(() => {
    wsListener = null;
  });
  return {
    cardPlanAndRun: vi.fn(),
    connectWs: vi.fn((cb: (version: number) => void) => {
      wsListener = cb;
      return wsCleanup;
    }),
    wsCleanup,
    emitReload: (version = 1) => wsListener?.(version),
    resetWs: () => {
      wsListener = null;
      wsCleanup.mockClear();
    },
  };
});

vi.mock("../lib/api", () => ({
  cardPlanAndRun: apiMocks.cardPlanAndRun,
  connectWs: apiMocks.connectWs,
}));

function setVisibility(state: DocumentVisibilityState) {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

function okJson(data: unknown) {
  return {
    ok: true,
    json: async () => data,
  } as Response;
}

describe("OrchestrateView polling and WebSocket reload", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    apiMocks.resetWs();
    apiMocks.connectWs.mockClear();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.restoreAllMocks();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  it("aborts all 4 in-flight requests on unmount and prevents post-unmount state updates", async () => {
    const signals: AbortSignal[] = [];
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});

    vi.spyOn(window, "fetch").mockImplementation((_input, init?: RequestInit) => {
      if (init?.signal) signals.push(init.signal);
      return new Promise((_resolve, reject) => {
        init?.signal?.addEventListener("abort", () => {
          reject(new DOMException("Aborted", "AbortError"));
        });
      });
    });

    const { unmount } = render(<OrchestrateView boardName="dev" />);

    expect(signals).toHaveLength(4);
    expect(signals.every((s) => !s.aborted)).toBe(true);

    unmount();

    await act(async () => {
      await Promise.resolve();
    });

    expect(signals.every((s) => s.aborted)).toBe(true);
    expect(apiMocks.wsCleanup).toHaveBeenCalledTimes(1);
    expect(errorSpy).not.toHaveBeenCalled();
  });

  it("does not schedule overlapping requests while a previous fetch is still pending (>4s)", async () => {
    let resolvers: Array<() => void> = [];
    const fetchSpy = vi.spyOn(window, "fetch").mockImplementation(() => {
      return new Promise((resolve) => {
        resolvers.push(() =>
          resolve(okJson({ agents: [], tasks: [], sessions: [], status: "idle" }))
        );
      });
    });

    render(<OrchestrateView boardName="dev" />);
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    // Advance 12s while the first batch is still pending: must NOT pile up requests.
    await act(async () => {
      vi.advanceTimersByTime(12_000);
      apiMocks.emitReload(2);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    // Resolve the first batch; next poll should run 4000ms after completion.
    await act(async () => {
      const pending = resolvers;
      resolvers = [];
      pending.forEach((fn) => fn());
      await Promise.resolve();
      await Promise.resolve();
    });

    await act(async () => {
      vi.advanceTimersByTime(3999);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(8);
  });

  it("sends zero requests over a 60s hidden window and refreshes once visible or on WS reload", async () => {
    const fetchSpy = vi.spyOn(window, "fetch").mockImplementation(async () =>
      okJson({ agents: [], tasks: [], sessions: [], status: "idle" })
    );

    render(<OrchestrateView boardName="dev" />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(fetchSpy).toHaveBeenCalledTimes(4);
    expect(screen.getByText("Agents")).toBeInTheDocument();

    // Hide tab for 60 seconds and send WS reload events: 0 requests sent.
    fetchSpy.mockClear();
    await act(async () => {
      setVisibility("hidden");
      vi.advanceTimersByTime(30_000);
      apiMocks.emitReload(10);
      vi.advanceTimersByTime(30_000);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(0);

    // Return to visible: one immediate catch-up batch (4 requests).
    await act(async () => {
      setVisibility("visible");
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    // Visible WS reload triggers immediate refresh (4 requests).
    await act(async () => {
      apiMocks.emitReload(11);
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(fetchSpy).toHaveBeenCalledTimes(8);
  });

  it("ignores AbortError when boardName changes without showing offline banner", async () => {
    const signals: AbortSignal[] = [];
    let callCount = 0;

    vi.spyOn(window, "fetch").mockImplementation((_input, init?: RequestInit) => {
      callCount += 1;
      if (init?.signal) signals.push(init.signal);
      if (callCount <= 4) {
        return new Promise((_resolve, reject) => {
          init?.signal?.addEventListener("abort", () => {
            reject(new DOMException("Aborted", "AbortError"));
          });
        });
      }
      return Promise.resolve(okJson({ agents: [], tasks: [], sessions: [], status: "idle" }));
    });

    const { rerender } = render(<OrchestrateView boardName="dev" />);
    expect(signals).toHaveLength(4);

    rerender(<OrchestrateView boardName="ops" />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(signals.slice(0, 4).every((s) => s.aborted)).toBe(true);
    expect(
      screen.queryByText("The board server is not answering. Reconnecting…")
    ).not.toBeInTheDocument();
  });
});
