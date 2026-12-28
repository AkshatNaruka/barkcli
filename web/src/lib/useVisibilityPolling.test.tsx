import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import {
  isAbortError,
  useVisibilityPolling,
  type PollReason,
} from "./useVisibilityPolling";

const wsMocks = vi.hoisted(() => {
  let listener: ((version: number) => void) | null = null;
  const cleanup = vi.fn(() => {
    listener = null;
  });
  const connectWs = vi.fn((cb: (version: number) => void) => {
    listener = cb;
    return cleanup;
  });
  return {
    connectWs,
    cleanup,
    emitReload: (version = 1) => listener?.(version),
    reset: () => {
      listener = null;
      connectWs.mockClear();
      cleanup.mockClear();
    },
  };
});

vi.mock("./api", () => ({
  connectWs: wsMocks.connectWs,
}));

function setVisibility(state: DocumentVisibilityState) {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: state,
  });
  document.dispatchEvent(new Event("visibilitychange"));
}

function deferred<T = void>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("useVisibilityPolling", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    wsMocks.reset();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  afterEach(() => {
    vi.useRealTimers();
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "visible",
    });
  });

  it("serializes polls with setTimeout after completion and skips overlapping calls", async () => {
    const first = deferred<void>();
    const second = deferred<void>();
    const calls: PollReason[] = [];
    const poll = vi.fn(async (_signal: AbortSignal, reason: PollReason) => {
      calls.push(reason);
      if (calls.length === 1) return first.promise;
      if (calls.length === 2) return second.promise;
    });

    renderHook(() =>
      useVisibilityPolling({
        poll,
        intervalMs: 4000,
        subscribeWs: true,
      })
    );

    expect(poll).toHaveBeenCalledTimes(1);
    expect(calls).toEqual(["initial"]);

    // Even if more than 4s elapses and WS/visibility events fire while in-flight,
    // no overlapping poll is started.
    await act(async () => {
      vi.advanceTimersByTime(12_000);
      wsMocks.emitReload(2);
      setVisibility("visible");
    });
    expect(poll).toHaveBeenCalledTimes(1);

    // Finish first poll; next poll should only run 4000ms AFTER completion.
    await act(async () => {
      first.resolve();
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(3999);
    });
    expect(poll).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(1);
    });
    expect(poll).toHaveBeenCalledTimes(2);
    expect(calls).toEqual(["initial", "interval"]);

    await act(async () => {
      second.resolve();
      await Promise.resolve();
    });
  });

  it("pauses timers when hidden and runs one immediate refresh on return to visible", async () => {
    const reasons: PollReason[] = [];
    const poll = vi.fn(async (_signal: AbortSignal, reason: PollReason) => {
      reasons.push(reason);
    });

    renderHook(() =>
      useVisibilityPolling({
        poll,
        intervalMs: 2500,
        subscribeWs: true,
      })
    );

    await act(async () => {
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(1);

    // Hide tab and advance a full 60s window + fire WS reload events: 0 polls must run.
    await act(async () => {
      setVisibility("hidden");
      vi.advanceTimersByTime(60_000);
      wsMocks.emitReload(3);
      wsMocks.emitReload(4);
      vi.advanceTimersByTime(10_000);
    });
    expect(poll).toHaveBeenCalledTimes(1);

    // Return to visible: exactly one immediate catch-up refresh runs.
    await act(async () => {
      setVisibility("visible");
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(2);
    expect(reasons).toEqual(["initial", "visibility"]);

    // After catch-up completes, periodic polling resumes.
    await act(async () => {
      vi.advanceTimersByTime(2500);
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(3);
    expect(reasons).toEqual(["initial", "visibility", "interval"]);
  });

  it("sends zero initial requests when mounted while hidden and refreshes once visible", async () => {
    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "hidden",
    });
    const poll = vi.fn(async () => {});

    renderHook(() =>
      useVisibilityPolling({
        poll,
        intervalMs: 4000,
        subscribeWs: true,
      })
    );

    await act(async () => {
      vi.advanceTimersByTime(60_000);
      wsMocks.emitReload(1);
    });
    expect(poll).toHaveBeenCalledTimes(0);

    await act(async () => {
      setVisibility("visible");
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(1);
  });

  it("refreshes on connectWs reload when visible and resets pending timer", async () => {
    const reasons: PollReason[] = [];
    const poll = vi.fn(async (_signal: AbortSignal, reason: PollReason) => {
      reasons.push(reason);
    });

    renderHook(() =>
      useVisibilityPolling({
        poll,
        intervalMs: 4000,
        subscribeWs: true,
      })
    );

    await act(async () => {
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(1);

    await act(async () => {
      vi.advanceTimersByTime(2000);
      wsMocks.emitReload(5);
      await Promise.resolve();
    });
    expect(poll).toHaveBeenCalledTimes(2);
    expect(reasons).toEqual(["initial", "ws"]);

    // Timer was reset from WS refresh completion, so 2000ms later should NOT fire yet.
    await act(async () => {
      vi.advanceTimersByTime(2000);
    });
    expect(poll).toHaveBeenCalledTimes(2);

    await act(async () => {
      vi.advanceTimersByTime(2000);
    });
    expect(poll).toHaveBeenCalledTimes(3);
  });

  it("aborts in-flight requests on unmount, enabled=false, or poll change and ignores AbortError", async () => {
    const signals: AbortSignal[] = [];
    const poll1 = vi.fn(
      (signal: AbortSignal) =>
        new Promise<void>((_resolve, reject) => {
          signals.push(signal);
          signal.addEventListener("abort", () => {
            reject(new DOMException("Aborted", "AbortError"));
          });
        })
    );
    const poll2 = vi.fn(
      (signal: AbortSignal) =>
        new Promise<void>((_resolve, reject) => {
          signals.push(signal);
          signal.addEventListener("abort", () => {
            reject(new DOMException("Aborted", "AbortError"));
          });
        })
    );

    const { rerender, unmount } = renderHook(
      ({ poll, enabled }: { poll: typeof poll1; enabled: boolean }) =>
        useVisibilityPolling({
          poll,
          intervalMs: 4000,
          enabled,
          subscribeWs: true,
        }),
      { initialProps: { poll: poll1, enabled: true } }
    );

    expect(signals).toHaveLength(1);
    expect(signals[0].aborted).toBe(false);

    // Changing poll dependency aborts previous cycle.
    rerender({ poll: poll2, enabled: true });
    expect(signals[0].aborted).toBe(true);
    expect(signals).toHaveLength(2);
    expect(signals[1].aborted).toBe(false);

    // Disabling aborts active cycle and cleans up WS subscription.
    rerender({ poll: poll2, enabled: false });
    expect(signals[1].aborted).toBe(true);
    expect(wsMocks.cleanup).toHaveBeenCalled();

    // Re-enabling starts fresh cycle, and unmount aborts it.
    rerender({ poll: poll2, enabled: true });
    expect(signals).toHaveLength(3);
    expect(signals[2].aborted).toBe(false);

    unmount();
    expect(signals[2].aborted).toBe(true);
  });

  it("recognizes DOMException and Error AbortError values", () => {
    expect(isAbortError(new DOMException("Aborted", "AbortError"))).toBe(true);
    const err = new Error("Aborted");
    err.name = "AbortError";
    expect(isAbortError(err)).toBe(true);
    expect(isAbortError(new Error("Network error"))).toBe(false);
    expect(isAbortError(null)).toBe(false);
  });
});
