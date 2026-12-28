import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, render, screen, waitFor } from "@testing-library/react";
import type { RunRecord, ThreadDetail, ThreadEvent } from "../lib/types";
import { clearThreadDetailCache } from "../threads/ThreadPane";

const renderStats = vi.hoisted(() => ({
  threadList: 0,
  inspectorPane: 0,
  surfacesPanel: 0,
  lastSurfacesThread: null as ThreadDetail | null | undefined,
  lastInspectorEvents: [] as ThreadEvent[],
  reset() {
    this.threadList = 0;
    this.inspectorPane = 0;
    this.surfacesPanel = 0;
    this.lastSurfacesThread = null;
    this.lastInspectorEvents = [];
  },
}));

function trackComponent<P extends object>(
  Original: React.ComponentType<P>,
  onRender: (props: P) => void
): React.ComponentType<P> {
  const maybeMemo = Original as unknown as {
    $$typeof?: symbol;
    type?: React.ComponentType<P>;
    compare?: ((prev: Readonly<P>, next: Readonly<P>) => boolean) | null;
  };
  if (maybeMemo && maybeMemo.$$typeof === Symbol.for("react.memo") && maybeMemo.type) {
    const Inner = maybeMemo.type;
    return React.memo(function TrackedMemo(props: P) {
      onRender(props);
      return React.createElement(Inner, props);
    }, maybeMemo.compare ?? undefined) as unknown as React.ComponentType<P>;
  }
  return function TrackedPlain(props: P) {
    onRender(props);
    return React.createElement(Original, props);
  };
}

vi.mock("./ThreadList", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./ThreadList")>();
  return {
    ...actual,
    ThreadList: trackComponent(actual.ThreadList, () => {
      renderStats.threadList += 1;
    }),
  };
});

vi.mock("./InspectorPane", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./InspectorPane")>();
  return {
    ...actual,
    InspectorPane: trackComponent(actual.InspectorPane, (props) => {
      renderStats.inspectorPane += 1;
      renderStats.lastInspectorEvents = props.events;
    }),
  };
});

vi.mock("./SurfacesPanel", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./SurfacesPanel")>();
  return {
    ...actual,
    SurfacesPanel: trackComponent(actual.SurfacesPanel, (props) => {
      renderStats.surfacesPanel += 1;
      renderStats.lastSurfacesThread = props.thread;
    }),
  };
});

const api = vi.hoisted(() => ({
  fetchThread: vi.fn(),
  fetchThreads: vi.fn(async () => []),
  connectWs: vi.fn(() => () => {}),
  deleteThread: vi.fn(async () => true),
  updateThread: vi.fn(async () => true),
  postThreadMessage: vi.fn(),
  startThreadChat: vi.fn(),
  stopThreadChat: vi.fn(),
  approveRun: vi.fn(),
  streamThreadUrl: vi.fn((id: string) => `/api/threads/${id}/stream`),
  startThreadRun: vi.fn(),
  startThreadBuild: vi.fn(),
  stopRun: vi.fn(),
  verifyContribution: vi.fn(),
  gitCommit: vi.fn(async () => null),
  gitPush: vi.fn(async () => null),
  mergeRun: vi.fn(),
  openInEditor: vi.fn(async () => null),
  answerThreadQuestion: vi.fn(),
  fetchProviders: vi.fn(async () => [
    { id: "opencode", name: "OpenCode", available: true, authenticated: true },
  ]),
  fetchProviderModels: vi.fn(async () => []),
  fetchRoles: vi.fn(async () => [{ id: "builder", name: "Builder" }]),
  getVoiceStatus: vi.fn(async () => ({ supported: false, recording: false })),
  startVoiceRecording: vi.fn(async () => false),
  stopVoiceRecording: vi.fn(async () => ({ text: "" })),
  cancelVoiceRecording: vi.fn(async () => {}),
  fetchReview: vi.fn(async () => null),
  fetchRunGate: vi.fn(async () => null),
  fetchWorktrees: vi.fn(async () => []),
  fetchDevServers: vi.fn(async () => []),
  runProjectCommand: vi.fn(async () => null),
  fetchOrchestra: vi.fn(async () => ({ plans: [], agents: [], runs: [] })),
  fetchThreadRuns: vi.fn(async () => []),
  fetchProjectSources: vi.fn(async () => []),
  fetchThreadContext: vi.fn(async () => null),
  fetchAgentScripts: vi.fn(async () => []),
  fetchAgentProfiles: vi.fn(async () => []),
  fetchDiff: vi.fn(async () => null),
  fetchReceipts: vi.fn(async () => []),
  fetchBoard: vi.fn(async () => null),
  fetchRecentProjects: vi.fn(async () => []),
}));

vi.mock("../lib/api", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../lib/api")>();
  return {
    ...actual,
    ...api,
  };
});
vi.mock("../lib/demoMode", () => ({ isDemoMode: () => false }));

import { ThreadsShell } from "./ThreadsShell";

class MockEventSource {
  static instances: MockEventSource[] = [];
  url: string;
  onopen: ((ev: Event) => void) | null = null;
  onerror: ((ev: Event) => void) | null = null;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  closed = false;

  constructor(url: string) {
    this.url = url;
    MockEventSource.instances.push(this);
  }

  emit(event: ThreadEvent) {
    this.onmessage?.(
      new MessageEvent("message", { data: JSON.stringify(event) })
    );
  }

  close() {
    this.closed = true;
  }
}

function makeBaseThread(extraEvents: ThreadEvent[] = [], runs: RunRecord[] = []): ThreadDetail {
  return {
    id: "thread-stream-1",
    card: {
      id: "thread-stream-1",
      title: "Streaming perf thread",
      column: "doing",
      description: "",
      priority: "high",
      labels: [],
      checklist: [],
      comments: [],
      attachments: [],
      links: [],
      acceptance_criteria: [],
      pinned: false,
      created_at: "2026-10-27T08:00:00Z",
      updated_at: "2026-10-27T08:00:00Z",
    },
    events: [
      {
        id: "ev-user-1",
        card_id: "thread-stream-1",
        seq: 1,
        kind: "user",
        author: "you",
        text: "Explain the streaming pipeline.",
        created_at: "2026-10-27T09:00:00Z",
      },
      ...extraEvents,
    ],
    runs,
  };
}

describe("ThreadsShell streaming isolation", () => {
  const OriginalEventSource = globalThis.EventSource;

  beforeEach(() => {
    clearThreadDetailCache();
    renderStats.reset();
    MockEventSource.instances = [];
    vi.clearAllMocks();
    (globalThis as unknown as { EventSource: typeof MockEventSource }).EventSource =
      MockEventSource;
    Object.defineProperty(window, "innerWidth", {
      configurable: true,
      writable: true,
      value: 1440,
    });
  });

  afterEach(() => {
    (globalThis as unknown as { EventSource: typeof EventSource }).EventSource =
      OriginalEventSource;
    window.location.hash = "";
  });

  it("keeps ThreadList and SurfacesPanel at zero extra renders across 100 assistant_delta SSE messages", async () => {
    window.location.hash = "#/chat?thread=thread-stream-1&board=dev";
    api.fetchThread.mockResolvedValue(makeBaseThread());

    render(
      <ThreadsShell
        boardName="dev"
        surfacesOpen={true}
        onToggleSurfaces={vi.fn()}
      />
    );

    expect(await screen.findByText("Streaming perf thread")).toBeInTheDocument();
    await waitFor(() => expect(MockEventSource.instances.length).toBe(1));
    await waitFor(() => expect(renderStats.lastSurfacesThread?.id).toBe("thread-stream-1"));

    const es = MockEventSource.instances[0];
    const initialListRenders = renderStats.threadList;
    const initialSurfacesRenders = renderStats.surfacesPanel;

    const start = performance.now();
    for (let i = 1; i <= 100; i++) {
      act(() => {
        es.emit({
          id: `delta-${i}`,
          card_id: "thread-stream-1",
          seq: i + 1,
          kind: "assistant_delta",
          author: "opencode",
          turn_id: "turn-1",
          text: `token_${i} `,
          created_at: "2026-10-27T09:00:01Z",
        });
      });
    }
    const elapsedMs = performance.now() - start;

    const deltaListRenders = renderStats.threadList - initialListRenders;
    const deltaSurfacesRenders = renderStats.surfacesPanel - initialSurfacesRenders;

    console.info(
      `[benchmark:SurfacesPanel] 100 assistant_delta tokens: ${elapsedMs.toFixed(2)}ms | ThreadList +${deltaListRenders} | SurfacesPanel +${deltaSurfacesRenders}`
    );

    expect(deltaListRenders).toBe(0);
    expect(deltaSurfacesRenders).toBe(0);
  });

  it("keeps ThreadList and InspectorPane at zero extra renders across 100 assistant_delta SSE messages", async () => {
    window.location.hash = "#/chat?thread=thread-stream-1&board=dev&panel=plan";
    api.fetchThread.mockResolvedValue(makeBaseThread());

    render(
      <ThreadsShell
        boardName="dev"
        surfacesOpen={true}
        onToggleSurfaces={vi.fn()}
      />
    );

    expect(await screen.findByText("Streaming perf thread")).toBeInTheDocument();
    await waitFor(() => expect(MockEventSource.instances.length).toBe(1));
    await waitFor(() => expect(renderStats.lastInspectorEvents.length).toBeGreaterThan(0));

    const es = MockEventSource.instances[0];
    const initialListRenders = renderStats.threadList;
    const initialInspectorRenders = renderStats.inspectorPane;

    const start = performance.now();
    for (let i = 1; i <= 100; i++) {
      act(() => {
        es.emit({
          id: `delta-insp-${i}`,
          card_id: "thread-stream-1",
          seq: i + 1,
          kind: "assistant_delta",
          author: "opencode",
          turn_id: "turn-2",
          text: `chunk_${i} `,
          created_at: "2026-10-27T09:00:01Z",
        });
      });
    }
    const elapsedMs = performance.now() - start;

    const deltaListRenders = renderStats.threadList - initialListRenders;
    const deltaInspectorRenders = renderStats.inspectorPane - initialInspectorRenders;

    console.info(
      `[benchmark:InspectorPane] 100 assistant_delta tokens: ${elapsedMs.toFixed(2)}ms | ThreadList +${deltaListRenders} | InspectorPane +${deltaInspectorRenders}`
    );

    expect(deltaListRenders).toBe(0);
    expect(deltaInspectorRenders).toBe(0);
  });

  it("updates SurfacesPanel when plan_proposed, plan_approved, run_started, and run_completed arrive", async () => {
    window.location.hash = "#/chat?thread=thread-stream-1&board=dev";
    let currentThread = makeBaseThread();
    api.fetchThread.mockImplementation(async () => structuredClone(currentThread));

    render(
      <ThreadsShell
        boardName="dev"
        surfacesOpen={true}
        onToggleSurfaces={vi.fn()}
      />
    );

    expect(await screen.findByText("Streaming perf thread")).toBeInTheDocument();
    await waitFor(() => expect(MockEventSource.instances.length).toBe(1));
    await waitFor(() => expect(renderStats.lastSurfacesThread?.id).toBe("thread-stream-1"));
    const es = MockEventSource.instances[0];

    // 1. plan_proposed arrives -> SurfacesPanel receives updated thread with plan_proposed
    const beforePlan = renderStats.surfacesPanel;
    const beforeStructuralListRenders = renderStats.threadList;
    await act(async () => {
      es.emit({
        id: "ev-plan-1",
        card_id: "thread-stream-1",
        seq: 2,
        kind: "plan_proposed",
        author: "barkcli",
        text: "Plan proposed",
        data: { summary: "Add streaming optimizations", children: [] },
        created_at: "2026-10-27T09:01:00Z",
      });
    });

    await waitFor(() => {
      expect(renderStats.surfacesPanel).toBeGreaterThan(beforePlan);
      expect(renderStats.lastSurfacesThread?.events.some((e) => e.kind === "plan_proposed")).toBe(true);
    });

    // 2. plan_approved arrives -> SurfacesPanel receives updated thread with plan_approved
    const beforeApprove = renderStats.surfacesPanel;
    await act(async () => {
      es.emit({
        id: "ev-plan-approved-1",
        card_id: "thread-stream-1",
        seq: 3,
        kind: "plan_approved",
        author: "you",
        text: "Plan approved",
        created_at: "2026-10-27T09:02:00Z",
      });
    });

    await waitFor(() => {
      expect(renderStats.surfacesPanel).toBeGreaterThan(beforeApprove);
      expect(renderStats.lastSurfacesThread?.events.some((e) => e.kind === "plan_approved")).toBe(true);
    });

    // 3. run_started arrives -> refreshSnapshot returns running run -> SurfacesPanel updates
    const runningRun: RunRecord = {
      id: "run-1",
      thread_id: "thread-stream-1",
      card_id: "thread-stream-1",
      ordinal: 1,
      provider: "opencode",
      status: "running",
      permission_mode: "auto",
      branch: "bark/stream-opt",
      started_at: "2026-10-27T09:03:00Z",
      diff_stats: { files: 0, additions: 0, deletions: 0 },
      usage: { input_tokens: 0, output_tokens: 0 },
    };
    currentThread = makeBaseThread(
      [
        {
          id: "ev-run-start",
          card_id: "thread-stream-1",
          seq: 4,
          kind: "run_started",
          author: "opencode",
          run_id: "run-1",
          text: "Run started",
          created_at: "2026-10-27T09:03:00Z",
        },
      ],
      [runningRun]
    );

    const beforeRunStart = renderStats.surfacesPanel;
    await act(async () => {
      es.emit(currentThread.events[currentThread.events.length - 1]);
    });

    await waitFor(() => {
      expect(renderStats.surfacesPanel).toBeGreaterThan(beforeRunStart);
      expect(renderStats.lastSurfacesThread?.runs?.[0]?.status).toBe("running");
    });

    // 4. run_completed arrives -> refreshSnapshot returns passed run -> SurfacesPanel updates
    const completedRun: RunRecord = {
      ...runningRun,
      status: "passed",
      ended_at: "2026-10-27T09:04:00Z",
      diff_stats: { files: 3, additions: 42, deletions: 12 },
    };
    currentThread = makeBaseThread(
      [
        ...currentThread.events.slice(1),
        {
          id: "ev-run-done",
          card_id: "thread-stream-1",
          seq: 5,
          kind: "run_completed",
          author: "opencode",
          run_id: "run-1",
          text: "Run completed",
          created_at: "2026-10-27T09:04:00Z",
        },
      ],
      [completedRun]
    );

    const beforeCompleteRenders = renderStats.surfacesPanel;
    await act(async () => {
      es.emit(currentThread.events[currentThread.events.length - 1]);
    });

    await waitFor(() => {
      expect(renderStats.surfacesPanel).toBeGreaterThan(beforeCompleteRenders);
      expect(renderStats.lastSurfacesThread?.runs?.[0]?.status).toBe("passed");
    });

    // ThreadList does not consume activeThread and stays memoized across structural updates.
    expect(renderStats.threadList).toBe(beforeStructuralListRenders);
  });

  it("updates InspectorPane when plan_proposed and plan_approved arrive", async () => {
    window.location.hash = "#/chat?thread=thread-stream-1&board=dev&panel=plan";
    api.fetchThread.mockResolvedValue(makeBaseThread());

    render(
      <ThreadsShell
        boardName="dev"
        surfacesOpen={true}
        onToggleSurfaces={vi.fn()}
      />
    );

    expect(await screen.findByText("Streaming perf thread")).toBeInTheDocument();
    await waitFor(() => expect(MockEventSource.instances.length).toBe(1));
    await waitFor(() => expect(renderStats.lastInspectorEvents.length).toBeGreaterThan(0));
    const es = MockEventSource.instances[0];

    const beforePlanRenders = renderStats.inspectorPane;
    await act(async () => {
      es.emit({
        id: "ev-insp-plan",
        card_id: "thread-stream-1",
        seq: 2,
        kind: "plan_proposed",
        author: "barkcli",
        text: "Plan proposed",
        data: { summary: "Inspector plan summary", children: [] },
        created_at: "2026-10-27T09:01:00Z",
      });
    });

    await waitFor(() => {
      expect(renderStats.inspectorPane).toBeGreaterThan(beforePlanRenders);
      expect(renderStats.lastInspectorEvents.some((e) => e.kind === "plan_proposed")).toBe(true);
    });

    const beforeApproveRenders = renderStats.inspectorPane;
    await act(async () => {
      es.emit({
        id: "ev-insp-approved",
        card_id: "thread-stream-1",
        seq: 3,
        kind: "plan_approved",
        author: "you",
        text: "Plan approved",
        created_at: "2026-10-27T09:02:00Z",
      });
    });

    await waitFor(() => {
      expect(renderStats.inspectorPane).toBeGreaterThan(beforeApproveRenders);
      expect(renderStats.lastInspectorEvents.some((e) => e.kind === "plan_approved")).toBe(true);
    });
  });
});
