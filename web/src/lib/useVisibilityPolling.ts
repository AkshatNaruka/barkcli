import { useEffect, useRef } from "react";
import { connectWs } from "./api";

export type PollReason = "initial" | "interval" | "visibility" | "ws" | "manual";

export interface UseVisibilityPollingOptions {
  /** Async callback executed for each poll cycle. */
  poll: (signal: AbortSignal, reason: PollReason) => Promise<void>;
  /**
   * Delay in milliseconds after each completed poll before scheduling the next poll.
   * Pass `null` or `<= 0` to disable periodic timers while keeping initial load,
   * visibility resume, and WebSocket reload support active.
   */
  intervalMs: number | null;
  /**
   * Master switch. When `false`, aborts any in-flight poll, clears timers,
   * and pauses visibility / WebSocket reload listeners. Defaults to `true`.
   */
  enabled?: boolean;
  /** Run an immediate poll when enabled and the document is visible. Defaults to `true`. */
  immediate?: boolean;
  /** Subscribe to `connectWs` reload events while enabled and visible. Defaults to `false`. */
  subscribeWs?: boolean;
}

export function isAbortError(err: unknown): boolean {
  return (
    typeof err === "object" &&
    err !== null &&
    "name" in err &&
    (err as { name?: unknown }).name === "AbortError"
  );
}

function isDocumentVisible(): boolean {
  return typeof document === "undefined" || document.visibilityState === "visible";
}

/**
 * Shared visibility-aware serialized polling hook modeled on ServerStatus:
 * - Tracks `inFlight` so overlapping polls never pile up.
 * - Schedules the next poll with `window.setTimeout` only after the previous poll settles.
 * - Passes a fresh `AbortSignal` per cycle and aborts it on unmount, disable, or `poll` change.
 * - Pauses timers when `document.visibilityState !== "visible"` and runs one catch-up poll on return.
 * - Optionally subscribes to `connectWs` reload events while visible.
 */
export function useVisibilityPolling({
  poll,
  intervalMs,
  enabled = true,
  immediate = true,
  subscribeWs = false,
}: UseVisibilityPollingOptions): void {
  const intervalMsRef = useRef<number | null>(intervalMs);
  intervalMsRef.current = intervalMs;

  const syncTimerRef = useRef<(() => void) | null>(null);

  useEffect(() => {
    if (!enabled) {
      syncTimerRef.current = null;
      return;
    }

    let alive = true;
    let inFlight = false;
    let timer: number | undefined;
    let activeController: AbortController | null = null;

    const clearTimer = () => {
      if (timer !== undefined) {
        window.clearTimeout(timer);
        timer = undefined;
      }
    };

    const scheduleNext = () => {
      clearTimer();
      const delay = intervalMsRef.current;
      if (!alive || inFlight || !isDocumentVisible() || delay == null || delay <= 0) {
        return;
      }
      timer = window.setTimeout(() => {
        timer = undefined;
        void run("interval");
      }, delay);
    };

    const run = async (reason: PollReason) => {
      if (!alive || inFlight || !isDocumentVisible()) return;
      clearTimer();
      inFlight = true;
      const controller = new AbortController();
      activeController = controller;
      try {
        await poll(controller.signal, reason);
      } catch (err) {
        if (!controller.signal.aborted && !isAbortError(err)) {
          // Callers handle their own domain errors; swallow unexpected rejections
          // so polling loops never emit unhandled promise rejections.
        }
      } finally {
        if (activeController === controller) {
          activeController = null;
        }
        inFlight = false;
        if (alive) {
          scheduleNext();
        }
      }
    };

    syncTimerRef.current = () => {
      if (!alive || inFlight) return;
      scheduleNext();
    };

    if (immediate) {
      if (isDocumentVisible()) {
        void run("initial");
      }
    } else {
      scheduleNext();
    }

    const onVisibilityChange = () => {
      if (!alive) return;
      if (!isDocumentVisible()) {
        clearTimer();
        return;
      }
      clearTimer();
      void run("visibility");
    };

    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisibilityChange);
    }

    const cleanupWs =
      subscribeWs && typeof connectWs === "function"
        ? connectWs(() => {
            if (!alive || !isDocumentVisible()) return;
            void run("ws");
          })
        : undefined;

    return () => {
      alive = false;
      syncTimerRef.current = null;
      clearTimer();
      if (activeController) {
        activeController.abort();
        activeController = null;
      }
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisibilityChange);
      }
      cleanupWs?.();
    };
  }, [poll, enabled, immediate, subscribeWs]);

  useEffect(() => {
    if (!enabled) return;
    syncTimerRef.current?.();
  }, [enabled, intervalMs]);
}
