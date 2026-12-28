import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

class MockWebSocket {
  static instances: MockWebSocket[] = [];
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSING = 2;
  static readonly CLOSED = 3;

  readonly url: string;
  readyState = MockWebSocket.OPEN;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event?: CloseEvent) => void) | null = null;
  onerror: ((event?: Event) => void) | null = null;
  onopen: ((event?: Event) => void) | null = null;
  closeCalls = 0;

  constructor(url: string) {
    this.url = url;
    MockWebSocket.instances.push(this);
  }

  close() {
    this.closeCalls += 1;
    if (this.readyState === MockWebSocket.CLOSED) return;
    this.readyState = MockWebSocket.CLOSED;
    this.onclose?.({} as CloseEvent);
  }

  simulateServerClose() {
    this.readyState = MockWebSocket.CLOSED;
    this.onclose?.({} as CloseEvent);
  }

  simulateMessage(payload: unknown) {
    const data = typeof payload === "string" ? payload : JSON.stringify(payload);
    this.onmessage?.({ data } as MessageEvent);
  }

  static openSockets() {
    return MockWebSocket.instances.filter((s) => s.readyState === MockWebSocket.OPEN);
  }
}

describe("connectWs shared WebSocket manager", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.useFakeTimers();
    MockWebSocket.instances = [];
    vi.stubGlobal("WebSocket", MockWebSocket);
    delete (window as any).acquireVsCodeApi;
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    delete (window as any).acquireVsCodeApi;
  });

  it("opens exactly 1 WebSocket for 3 concurrent callers and fans out reload events", async () => {
    const { connectWs } = await import("./api");

    const appCb = vi.fn();
    const statusBarCb = vi.fn();
    const threadListCb = vi.fn();

    const cleanApp = connectWs(appCb);
    const cleanStatus = connectWs(statusBarCb);
    const cleanThreads = connectWs(threadListCb);

    expect(MockWebSocket.instances).toHaveLength(1);
    expect(MockWebSocket.openSockets()).toHaveLength(1);
    expect(MockWebSocket.instances[0].url).toMatch(/^ws:\/\/localhost:3000\/ws/);

    MockWebSocket.instances[0].simulateMessage({ type: "reload", version: 7 });

    expect(appCb).toHaveBeenCalledTimes(1);
    expect(appCb).toHaveBeenCalledWith(7);
    expect(statusBarCb).toHaveBeenCalledTimes(1);
    expect(statusBarCb).toHaveBeenCalledWith(7);
    expect(threadListCb).toHaveBeenCalledTimes(1);
    expect(threadListCb).toHaveBeenCalledWith(7);

    // Non-numeric / missing version falls back to 0
    MockWebSocket.instances[0].simulateMessage({ type: "reload" });
    expect(appCb).toHaveBeenLastCalledWith(0);

    cleanApp();
    cleanStatus();
    cleanThreads();
    expect(MockWebSocket.openSockets()).toHaveLength(0);
  });

  it("keeps 1 open WebSocket, 5 reload refetches, and 1 bark-contribution event after 10 navigation cycles", async () => {
    const { connectWs } = await import("./api");

    let httpRefetches = 0;
    const contributionEvents: CustomEvent[] = [];
    const onContribution = (e: Event) => {
      contributionEvents.push(e as CustomEvent);
    };
    window.addEventListener("bark-contribution", onContribution);

    // Always-mounted callers on chat surface:
    // App refetches /api/board + /api/review/queue (2 requests)
    const appCb = vi.fn(() => {
      httpRefetches += 2;
    });
    // GlobalStatusBar refetches /api/ping + /api/git/worktrees (2 requests)
    const statusBarCb = vi.fn(() => {
      httpRefetches += 2;
    });
    // Initial chat surface: ThreadList refetches /api/threads (1 request)
    let threadListCb = vi.fn(() => {
      httpRefetches += 1;
    });

    const cleanApp = connectWs(appCb);
    const cleanStatus = connectWs(statusBarCb);
    let cleanRoute = connectWs(threadListCb);

    // Baseline check on initial chat load
    expect(MockWebSocket.openSockets()).toHaveLength(1);

    const staleCallbacks: ReturnType<typeof vi.fn>[] = [];

    // 10 chat <-> review navigation cycles (ending back on chat)
    for (let i = 0; i < 10; i++) {
      // Navigate chat -> review
      staleCallbacks.push(threadListCb);
      cleanRoute();
      const reviewCb = vi.fn(() => {
        httpRefetches += 2;
      });
      cleanRoute = connectWs(reviewCb);

      // Allow any leaked reconnect timers to fire if broken
      vi.advanceTimersByTime(3500);

      // Navigate review -> chat
      staleCallbacks.push(reviewCb);
      cleanRoute();
      threadListCb = vi.fn(() => {
        httpRefetches += 1;
      });
      cleanRoute = connectWs(threadListCb);

      vi.advanceTimersByTime(3500);
    }

    // Still exactly 1 socket ever opened and currently open
    expect(MockWebSocket.instances).toHaveLength(1);
    expect(MockWebSocket.openSockets()).toHaveLength(1);

    // Server broadcasts reload
    MockWebSocket.instances[0].simulateMessage({ type: "reload", version: 99 });

    expect(appCb).toHaveBeenCalledTimes(1);
    expect(statusBarCb).toHaveBeenCalledTimes(1);
    expect(threadListCb).toHaveBeenCalledTimes(1);
    expect(httpRefetches).toBe(5);
    for (const stale of staleCallbacks) {
      expect(stale).not.toHaveBeenCalled();
    }

    // Server broadcasts contribution_* event
    const payload = { type: "contribution_updated", node_id: "c-1" };
    MockWebSocket.instances[0].simulateMessage(payload);

    expect(contributionEvents).toHaveLength(1);
    expect(contributionEvents[0].detail).toEqual(payload);

    window.removeEventListener("bark-contribution", onContribution);
    cleanRoute();
    cleanStatus();
    cleanApp();
    expect(MockWebSocket.openSockets()).toHaveLength(0);
  });

  it("closes WebSocket and cancels pending 3000ms reconnect timer when all callers unsubscribe", async () => {
    const { connectWs } = await import("./api");

    const cb1 = vi.fn();
    const cb2 = vi.fn();
    const clean1 = connectWs(cb1);
    const clean2 = connectWs(cb2);

    expect(MockWebSocket.instances).toHaveLength(1);
    const firstSocket = MockWebSocket.instances[0];

    // Simulate unexpected drop -> schedules 3000ms reconnect timer
    firstSocket.simulateServerClose();
    expect(MockWebSocket.openSockets()).toHaveLength(0);

    // Unsubscribe all callers before timer fires
    clean1();
    clean2();

    // Advance well past 3000ms -> 0 reconnects should occur
    vi.advanceTimersByTime(15000);
    expect(MockWebSocket.instances).toHaveLength(1);
    expect(MockWebSocket.openSockets()).toHaveLength(0);

    // Now test clean close while socket is still open
    const cb3 = vi.fn();
    const clean3 = connectWs(cb3);
    expect(MockWebSocket.instances).toHaveLength(2);
    const secondSocket = MockWebSocket.instances[1];

    clean3();
    expect(secondSocket.closeCalls).toBe(1);
    expect(secondSocket.onmessage).toBeNull();
    expect(secondSocket.onclose).toBeNull();

    vi.advanceTimersByTime(15000);
    expect(MockWebSocket.instances).toHaveLength(2);
    expect(MockWebSocket.openSockets()).toHaveLength(0);
  });

  it("schedules exactly 1 reconnect after 3000ms on unexpected close while subscribers remain active", async () => {
    const { connectWs } = await import("./api");

    const cb1 = vi.fn();
    const cb2 = vi.fn();
    const clean1 = connectWs(cb1);
    const clean2 = connectWs(cb2);

    expect(MockWebSocket.instances).toHaveLength(1);
    const firstSocket = MockWebSocket.instances[0];

    // Trigger unexpected close (even if fired twice, only 1 timer should be scheduled)
    firstSocket.simulateServerClose();
    firstSocket.simulateServerClose();

    // Before 3000ms: no reconnect yet
    vi.advanceTimersByTime(2999);
    expect(MockWebSocket.instances).toHaveLength(1);

    // At 3000ms: exactly 1 new socket opened
    vi.advanceTimersByTime(1);
    expect(MockWebSocket.instances).toHaveLength(2);
    expect(MockWebSocket.openSockets()).toHaveLength(1);

    // Subsequent reload delivers to all active subscribers
    MockWebSocket.instances[1].simulateMessage({ type: "reload", version: 123 });
    expect(cb1).toHaveBeenCalledTimes(1);
    expect(cb1).toHaveBeenCalledWith(123);
    expect(cb2).toHaveBeenCalledTimes(1);
    expect(cb2).toHaveBeenCalledWith(123);

    clean1();
    clean2();
  });

  it("isolates throwing subscriber callbacks so remaining subscribers still receive reload events", async () => {
    const { connectWs } = await import("./api");

    const throwingCb = vi.fn(() => {
      throw new Error("boom");
    });
    const healthyCb = vi.fn();

    const clean1 = connectWs(throwingCb);
    const clean2 = connectWs(healthyCb);

    MockWebSocket.instances[0].simulateMessage({ type: "reload", version: 5 });

    expect(throwingCb).toHaveBeenCalledTimes(1);
    expect(healthyCb).toHaveBeenCalledTimes(1);
    expect(healthyCb).toHaveBeenCalledWith(5);

    clean1();
    clean2();
  });

  it("tracks multiple subscribers in a Set in VS Code mode without overwriting each other", async () => {
    (window as any).acquireVsCodeApi = () => ({ postMessage: vi.fn() });
    const { connectWs } = await import("./api");

    const cb1 = vi.fn();
    const cb2 = vi.fn();
    const clean1 = connectWs(cb1);
    const clean2 = connectWs(cb2);

    // Should not open a browser WebSocket in VS Code mode
    expect(MockWebSocket.instances).toHaveLength(0);

    // First 'load' message is initial load (does not trigger reload callbacks)
    window.dispatchEvent(
      new MessageEvent("message", { data: { type: "load", yaml: "name: demo\ncards: []\n" } })
    );
    expect(cb1).not.toHaveBeenCalled();
    expect(cb2).not.toHaveBeenCalled();

    // Subsequent 'load' message triggers BOTH callbacks
    window.dispatchEvent(
      new MessageEvent("message", { data: { type: "load", yaml: "name: demo\ncards: []\n" } })
    );
    expect(cb1).toHaveBeenCalledTimes(1);
    expect(cb2).toHaveBeenCalledTimes(1);

    // Unsubscribing cb1 leaves cb2 active
    clean1();
    window.dispatchEvent(
      new MessageEvent("message", { data: { type: "load", yaml: "name: demo\ncards: []\n" } })
    );
    expect(cb1).toHaveBeenCalledTimes(1);
    expect(cb2).toHaveBeenCalledTimes(2);

    clean2();
  });
});

describe("fetchProviderModels TTL cache and invalidation", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.useFakeTimers();
    delete (window as any).acquireVsCodeApi;
  });

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    delete (window as any).acquireVsCodeApi;
  });

  it("caches successful responses within TTL and refetches after expiry", async () => {
    let modelCalls = 0;
    const mockFetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/providers/opencode/models") {
        modelCalls += 1;
        return new Response(JSON.stringify([`model-v${modelCalls}`]), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("{}", { status: 200, headers: { "Content-Type": "application/json" } });
    });
    vi.stubGlobal("fetch", mockFetch);

    const { fetchProviderModels } = await import("./api");

    const first = await fetchProviderModels("opencode");
    expect(first).toEqual(["model-v1"]);
    expect(modelCalls).toBe(1);

    // Re-fetching within TTL returns cached result with 0 additional HTTP requests
    first.push("mutated-locally");
    const second = await fetchProviderModels("opencode");
    expect(second).toEqual(["model-v1"]);
    expect(modelCalls).toBe(1);

    // Advancing past the 60s TTL triggers a fresh request
    vi.advanceTimersByTime(60_001);
    const third = await fetchProviderModels("opencode");
    expect(third).toEqual(["model-v2"]);
    expect(modelCalls).toBe(2);
  });

  it("deduplicates concurrent in-flight requests for the same provider", async () => {
    let modelCalls = 0;
    let resolveFetch!: (res: Response) => void;
    const mockFetch = vi.fn((input: RequestInfo | URL) => {
      const url = String(input);
      if (url === "/api/providers/claude/models") {
        modelCalls += 1;
        return new Promise<Response>((resolve) => {
          resolveFetch = resolve;
        });
      }
      return Promise.resolve(
        new Response("{}", { status: 200, headers: { "Content-Type": "application/json" } })
      );
    });
    vi.stubGlobal("fetch", mockFetch);

    const { fetchProviderModels } = await import("./api");

    const p1 = fetchProviderModels("claude");
    const p2 = fetchProviderModels("claude");
    const p3 = fetchProviderModels("claude");
    await vi.advanceTimersByTimeAsync(0);
    expect(modelCalls).toBe(1);

    resolveFetch(
      new Response(JSON.stringify(["sonnet", "opus"]), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      })
    );

    const [r1, r2, r3] = await Promise.all([p1, p2, p3]);
    expect(r1).toEqual(["sonnet", "opus"]);
    expect(r2).toEqual(["sonnet", "opus"]);
    expect(r3).toEqual(["sonnet", "opus"]);
    expect(modelCalls).toBe(1);
  });

  it("does not cache HTTP errors or network failures", async () => {
    let attempt = 0;
    const mockFetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url !== "/api/providers/codex/models") {
        return new Response("{}", { status: 200, headers: { "Content-Type": "application/json" } });
      }
      attempt += 1;
      if (attempt === 1) {
        return new Response("error", { status: 500 });
      }
      if (attempt === 2) {
        throw new Error("network down");
      }
      return new Response(JSON.stringify(["recovered-model"]), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", mockFetch);

    const { fetchProviderModels } = await import("./api");

    expect(await fetchProviderModels("codex")).toEqual([]);
    expect(await fetchProviderModels("codex")).toEqual([]);
    expect(await fetchProviderModels("codex")).toEqual(["recovered-model"]);
    expect(attempt).toBe(3);

    // Now cached after recovery
    expect(await fetchProviderModels("codex")).toEqual(["recovered-model"]);
    expect(attempt).toBe(3);
  });

  it("invalidates all providers on syncAllModels and single provider on custom model mutations", async () => {
    let opencodeVersion = 1;
    let claudeVersion = 1;
    const mockFetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url === "/api/providers/opencode/models") {
        return new Response(JSON.stringify([`opencode-v${opencodeVersion}`]), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url === "/api/providers/claude/models") {
        return new Response(JSON.stringify([`claude-v${claudeVersion}`]), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url === "/api/models/custom" && init?.method === "POST") {
        return new Response(JSON.stringify({ ok: true, models: ["custom-1"] }), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      if (url === "/api/models/sync" && init?.method === "POST") {
        return new Response(
          JSON.stringify({
            success: true,
            syncedAt: "2026-12-27T00:00:00Z",
            autoSync: true,
            totalModels: 2,
            providers: [],
            customModels: {},
          }),
          { status: 200, headers: { "Content-Type": "application/json" } }
        );
      }
      return new Response("{}", { status: 200 });
    });
    vi.stubGlobal("fetch", mockFetch);

    const { fetchProviderModels, addCustomModel, removeCustomModel, syncAllModels } =
      await import("./api");

    expect(await fetchProviderModels("opencode")).toEqual(["opencode-v1"]);
    expect(await fetchProviderModels("claude")).toEqual(["claude-v1"]);

    // addCustomModel invalidates only opencode
    opencodeVersion = 2;
    claudeVersion = 2;
    await addCustomModel("opencode", "my-custom");
    expect(await fetchProviderModels("opencode")).toEqual(["opencode-v2"]);
    expect(await fetchProviderModels("claude")).toEqual(["claude-v1"]);

    // removeCustomModel invalidates only opencode
    opencodeVersion = 3;
    await removeCustomModel("opencode", "my-custom");
    expect(await fetchProviderModels("opencode")).toEqual(["opencode-v3"]);
    expect(await fetchProviderModels("claude")).toEqual(["claude-v1"]);

    // syncAllModels invalidates every provider
    opencodeVersion = 4;
    claudeVersion = 4;
    await syncAllModels();
    expect(await fetchProviderModels("opencode")).toEqual(["opencode-v4"]);
    expect(await fetchProviderModels("claude")).toEqual(["claude-v4"]);
  });

  it("keeps App.tsx free of dead agentsActive state and /api/agents board-edit refetch", () => {
    const sources = import.meta.glob("../App.tsx", {
      query: "?raw",
      import: "default",
      eager: true,
    }) as Record<string, string>;
    const appSource = Object.values(sources)[0] ?? "";
    expect(appSource.length).toBeGreaterThan(0);
    expect(appSource).not.toContain("agentsActive");
    expect(appSource).not.toContain('fetch("/api/agents")');
  });
});
