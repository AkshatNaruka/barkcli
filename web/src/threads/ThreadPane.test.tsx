import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ThreadDetail, RunRecord } from "../lib/types";
import { ThreadPane, clearThreadDetailCache } from "./ThreadPane";

const markdownStats = vi.hoisted(() => ({
  renderCount: 0,
  totalParseMs: 0,
  reset() {
    this.renderCount = 0;
    this.totalParseMs = 0;
  },
}));

vi.mock("react-markdown", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react-markdown")>();
  const ActualMarkdown = actual.default;
  return {
    ...actual,
    default: function TrackedReactMarkdown(props: Parameters<typeof ActualMarkdown>[0]) {
      markdownStats.renderCount += 1;
      const start = performance.now();
      const result = ActualMarkdown(props);
      markdownStats.totalParseMs += performance.now() - start;
      return result;
    },
  };
});

const api = vi.hoisted(() => ({
  fetchThread: vi.fn(),
  postThreadMessage: vi.fn(),
  startThreadChat: vi.fn(),
  stopThreadChat: vi.fn(),
  approveRun: vi.fn(),
  approvePlan: vi.fn(),
  rejectPlan: vi.fn(),
  streamThreadUrl: vi.fn(() => "/api/thread/stream"),
  fetchSessionTranscript: vi.fn(),
  stopSession: vi.fn(),
  steerSession: vi.fn(),
  forkSession: vi.fn(),
  raceTask: vi.fn(),
  startThreadRun: vi.fn(),
  startThreadBuild: vi.fn(),
  stopRun: vi.fn(),
  mergeRun: vi.fn(),
  fetchProviders: vi.fn(async () => [
    { id: "opencode", name: "OpenCode", available: true, authenticated: true },
  ]),
  fetchProviderModels: vi.fn(async () => []),
  fetchRoles: vi.fn(async () => [
    { id: "builder", name: "Builder" },
    { id: "reviewer", name: "Reviewer" },
  ]),
  getVoiceStatus: vi.fn(async () => ({ supported: true, recording: false })),
  startVoiceRecording: vi.fn(async () => true),
  stopVoiceRecording: vi.fn(async () => ({ text: "" })),
  cancelVoiceRecording: vi.fn(async () => {}),
}));

const demo = vi.hoisted(() => ({
  isDemoMode: vi.fn(() => true),
}));

vi.mock("../lib/api", () => api);
vi.mock("../lib/demo", () => demo);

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

  close() {
    this.closed = true;
  }

  emitOpen() {
    this.onopen?.(new Event("open"));
  }

  emitError() {
    this.onerror?.(new Event("error"));
  }

  emitMessage(data: unknown) {
    this.onmessage?.(new MessageEvent("message", { data: JSON.stringify(data) }));
  }
}

function setDocumentHidden(hidden: boolean) {
  Object.defineProperty(document, "hidden", {
    configurable: true,
    get: () => hidden,
  });
}

const detail: ThreadDetail = {
  id: "demo-mode",
  card: {
    id: "demo-mode",
    title: "Static demo hosting",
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
    updated_at: "2026-10-27T11:00:00Z",
  },
  events: [
    {
      id: "ev-1",
      card_id: "demo-mode",
      kind: "user",
      author: "you",
      text: "Make the static demo a real surface.",
      created_at: "2026-10-27T09:00:00Z",
    },
    {
      id: "ev-2",
      card_id: "demo-mode",
      kind: "assistant",
      author: "orbiter",
      text: "Implemented it.\n\n- local store\n- seven surfaces",
      created_at: "2026-10-27T09:30:00Z",
    },
  ],
};

const run: RunRecord = {
  id: "run_1", thread_id: detail.id, card_id: detail.id, ordinal: 1,
  provider: "opencode", model: "chosen-model", status: "passed", permission_mode: "auto",
  worktree: "/isolated/worktree", branch: "bark/private-branch", started_at: "2026-11-02T08:00:00Z",
  diff_stats: { files: 2, additions: 8, deletions: 0 }, usage: { input_tokens: 100, output_tokens: 20 },
  gate: { passed: true, command: "npm test", finished_at: "2026-11-02T08:01:00Z",
    verification: { outcome: "passed", tested_head: "tested", target_head: "target", exit_code: 0 } },
};

describe("ThreadPane", () => {
  beforeEach(() => {
    clearThreadDetailCache();
    markdownStats.reset();
    vi.clearAllMocks();
    demo.isDemoMode.mockReturnValue(true);
    MockEventSource.instances = [];
    setDocumentHidden(false);
  });
  it("loads the thread, renders prose, and sends a message", async () => {
    api.fetchThread.mockResolvedValue(detail);
    api.postThreadMessage.mockResolvedValue({
      id: "ev-3",
      card_id: "demo-mode",
      kind: "user",
      author: "you",
      text: "Please add a regression test.",
      created_at: "2026-10-27T12:00:00Z",
    });
    const onSelectCard = vi.fn();
    const onRefreshInbox = vi.fn();
    const user = userEvent.setup();

    render(
      <ThreadPane
        threadId="demo-mode"
        boardName="dev"
        onSelectCard={onSelectCard}
        onRefreshInbox={onRefreshInbox}
      />
    );

    expect(await screen.findByText("Static demo hosting")).toBeInTheDocument();
    expect(screen.getByText("Make the static demo a real surface.")).toBeInTheDocument();
    expect(screen.getByText("Implemented it.")).toBeInTheDocument();
    expect(onSelectCard).toHaveBeenCalled();

    const composer = screen.getByTestId("thread-composer");
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Plan/ }));
    await user.type(composer, "Please add a regression test.");
    await user.keyboard("{Meta>}{Enter}{/Meta}");

    await waitFor(() =>
      expect(api.postThreadMessage).toHaveBeenCalledWith(
        "demo-mode",
        "Please add a regression test.",
        {
          author: "you",
          backend: "opencode",
          model: undefined,
          mode: "plan_first",
          board: "dev",
        }
      )
    );
    expect(await screen.findByText("Please add a regression test.")).toBeInTheDocument();
    expect(onRefreshInbox).toHaveBeenCalled();
  });

  it("asks the local agent when Ask is selected", async () => {
    api.fetchThread.mockResolvedValue(detail);
    api.startThreadChat.mockResolvedValue({
      ok: true,
      turn_id: "chat_1",
      provider: "opencode",
      board: "dev",
      mode: "ask",
    });
    const user = userEvent.setup();

    render(<ThreadPane threadId="demo-mode" boardName="dev" />);
    await screen.findByText("Static demo hosting");

    const composer = screen.getByTestId("thread-composer");
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Ask/ }));
    await user.type(composer, "Where is the auth middleware?");
    await user.keyboard("{Meta>}{Enter}{/Meta}");

    await waitFor(() =>
      expect(api.startThreadChat).toHaveBeenCalledWith("demo-mode", {
        text: "Where is the auth middleware?",
        provider: "opencode",
        model: undefined,
        board: "dev",
      })
    );
    expect(api.postThreadMessage).not.toHaveBeenCalledWith(
      "demo-mode",
      "Where is the auth middleware?",
      expect.anything()
    );
  });

  it("sends coding follow-ups to the build runtime when Build is selected", async () => {
    api.fetchThread.mockResolvedValue(detail);
    api.postThreadMessage.mockResolvedValue({ id: "followup", kind: "user", text: "Now add tests" });
    api.startThreadBuild.mockResolvedValue({ id: "run_followup", status: "running", diff_stats: { files: 0, additions: 0, deletions: 0 } });
    const user = userEvent.setup();
    render(<ThreadPane threadId="demo-mode" boardName="dev" />);
    await screen.findByText("Static demo hosting");
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    await user.type(screen.getByTestId("thread-composer"), "Now add tests");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(api.startThreadBuild).toHaveBeenCalledWith("demo-mode",
      expect.objectContaining({ prompt: "Now add tests", provider: "opencode", board: "dev" })));
    expect(api.startThreadChat).not.toHaveBeenCalled();
  });

  it("routes simple questions to chat even when Build is selected", async () => {
    api.fetchThread.mockResolvedValue(detail);
    api.startThreadChat.mockResolvedValue({ ok: true, turn_id: "chat_q", provider: "opencode", board: "dev", mode: "ask" });
    const user = userEvent.setup();
    render(<ThreadPane threadId="demo-mode" boardName="dev" />);
    await screen.findByText("Static demo hosting");
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    await user.type(screen.getByTestId("thread-composer"), "What does this project do?");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(api.startThreadChat).toHaveBeenCalledWith("demo-mode", {
      text: "What does this project do?",
      provider: "opencode",
      model: undefined,
      board: "dev",
    }));
    expect(api.startThreadBuild).not.toHaveBeenCalled();
  });

  it("renders streamed assistant deltas as one bubble", async () => {
    api.fetchThread.mockResolvedValue({
      ...detail,
      events: [
        ...detail.events,
        {
          id: "d1",
          card_id: "demo-mode",
          kind: "assistant_delta",
          author: "opencode",
          text: "The answer ",
          created_at: "2026-10-27T10:00:00Z",
          turn_id: "chat_1",
        },
        {
          id: "d2",
          card_id: "demo-mode",
          kind: "assistant_delta",
          author: "opencode",
          text: "is in the middleware.",
          created_at: "2026-10-27T10:00:01Z",
          turn_id: "chat_1",
        },
      ],
    });

    render(<ThreadPane threadId="demo-mode" boardName="dev" />);
    expect(
      await screen.findByText("The answer is in the middleware.")
    ).toBeInTheDocument();
    expect(screen.queryByText("The answer ")).not.toBeInTheDocument();
  });

  it("offers a retry when the thread cannot be loaded", async () => {
    api.fetchThread.mockRejectedValueOnce(new Error("server starting")).mockResolvedValue(detail);
    const user = userEvent.setup();

    render(<ThreadPane threadId="demo-mode" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load this thread");

    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Static demo hosting")).toBeInTheDocument();
    expect(api.fetchThread).toHaveBeenCalledTimes(2);
  });

  it("toggles the workbench from the thread header", async () => {
    api.fetchThread.mockResolvedValue(detail);
    const onOpenInspector = vi.fn();
    const user = userEvent.setup();

    render(
      <ThreadPane threadId="demo-mode" inspectorOpen onOpenInspector={onOpenInspector} />
    );
    expect(await screen.findByText("Static demo hosting")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Hide thread panel" }));
    expect(onOpenInspector).toHaveBeenCalled();
  });
  it("keeps technical evidence behind Details and opens changes contextually", async () => {
    api.fetchThread.mockResolvedValue({ ...detail, runs: [run], events: [...detail.events, {
      id: "log-1", card_id: detail.id, kind: "log", text: "private diagnostic", author: "agent", created_at: run.started_at,
    }, { id: "done-1", card_id: detail.id, kind: "run_completed", text: "Run completed (exit 0)", author: "agent", created_at: run.started_at }] });
    const onReview = vi.fn();
    const user = userEvent.setup();
    render(<ThreadPane threadId={detail.id} boardName="dev" onReview={onReview} />);
    await screen.findByText("Static demo hosting");
    expect(screen.getByText("Checks passed")).toBeInTheDocument();
    expect(screen.queryByText("dev.board")).not.toBeInTheDocument();
    expect(screen.queryByText(run.worktree!)).not.toBeInTheDocument();
    expect(screen.queryByText("private diagnostic")).not.toBeInTheDocument();
    expect(screen.queryByText("Run completed (exit 0)")).not.toBeInTheDocument();
    expect(screen.queryByText(/operations/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "2 files changed" }));
    expect(onReview).toHaveBeenCalledOnce();
    const detailsSummary = document.querySelector("details.thread-details > summary");
    expect(detailsSummary).toBeTruthy();
    await user.click(detailsSummary!);
    expect(await screen.findByText(run.worktree!)).toBeInTheDocument();
    // Activity log events render as labeled details rows inside the opened Details section.
    expect(screen.getAllByText("private diagnostic").length).toBeGreaterThan(0);
  });

  it("keeps failed checks and actionable errors visible while details stay closed", async () => {
    api.fetchThread.mockResolvedValue({ ...detail, runs: [{ ...run, status: "failed", error: "The verification command exited with code 1", gate: {
      ...run.gate, passed: false, verification: { ...run.gate!.verification, outcome: "failed", exit_code: 1 },
    } }] });
    render(<ThreadPane threadId={detail.id} />);
    expect(await screen.findByText("Checks failed")).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("verification command exited with code 1");
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
    expect(screen.queryByText(run.worktree!)).not.toBeInTheDocument();
  });

  it("offers one Stop even with Details open and keeps the next draft editable", async () => {
    const active = { ...run, status: "running", gate: undefined };
    api.fetchThread.mockResolvedValue({ ...detail, runs: [active] });
    api.stopRun.mockResolvedValue({ ...active, status: "interrupted" });
    const user = userEvent.setup();
    render(<ThreadPane threadId={detail.id} />);
    await screen.findByText("Building");
    const details = document.querySelector("details.thread-details");
    const detailsSummary = details?.querySelector("summary");
    expect(detailsSummary).toBeTruthy();
    if (details instanceof HTMLDetailsElement && !details.open) {
      await user.click(detailsSummary!);
    }
    await screen.findByText(run.worktree!);
    expect(screen.getAllByRole("button", { name: "Stop" })).toHaveLength(1);
    await user.type(screen.getByTestId("thread-composer"), "Keep this next prompt");
    await user.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(api.stopRun).toHaveBeenCalledWith("run_1"));
    expect(screen.getByTestId("thread-composer")).toHaveValue("Keep this next prompt");
    expect(await screen.findByText("Stopped")).toBeInTheDocument();
  });

  it("renders reply code and lists as Markdown without executing HTML or loading images", async () => {
    api.fetchThread.mockResolvedValue({ ...detail, events: [{ ...detail.events[1], text:
      "Use `hello.txt`.\n\n```js\nconsole.log('hello');\n```\n\n1. Read it\n2. Run tests\n\n<script>alert('no')</script>\n\n![tracker](https://example.invalid/pixel)" }] });
    const { container } = render(<ThreadPane threadId={detail.id} />);
    await screen.findByText("hello.txt");
    expect(container.querySelector("code")).toHaveTextContent("hello.txt");
    expect(container.querySelector("pre code")).toHaveTextContent("console.log('hello');");
    expect(container.querySelectorAll("ol li")).toHaveLength(2);
    expect(container.querySelector("script, img")).toBeNull();
  });

  it("provides copy and reuse actions on user messages and copies text", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    api.fetchThread.mockResolvedValue(detail);

    render(<ThreadPane threadId={detail.id} />);
    await screen.findByText("Static demo hosting");

    const copyBtn = screen.getByRole("button", { name: "Copy prompt" });
    await user.click(copyBtn);
    expect(writeText).toHaveBeenCalledWith("Make the static demo a real surface.");

    const reuseBtn = screen.getByRole("button", { name: "Reuse prompt" });
    await user.click(reuseBtn);
    expect(screen.getByTestId("thread-composer")).toHaveValue("Make the static demo a real surface.");
  });

  it("offers prompt suggestion chips that populate the composer", async () => {
    api.fetchThread.mockResolvedValue(detail);
    const user = userEvent.setup();

    render(<ThreadPane threadId={detail.id} />);
    await screen.findByText("Static demo hosting");

    const chip = screen.getByRole("button", { name: "Explain project architecture" });
    expect(chip).toBeInTheDocument();
    await user.click(chip);
    expect(screen.getByTestId("thread-composer")).toHaveValue("Explain project architecture");
  });

  it("hides code-fix suggestions and explains auth failures", async () => {
    const failed = {
      ...run,
      status: "failed" as const,
      error: "No valid API key found. Send Authorization: Bearer thk_live_…",
    };
    api.fetchThread.mockResolvedValue({ ...detail, runs: [failed] });

    render(<ThreadPane threadId={detail.id} />);
    expect(await screen.findByText(/provider sign-in problem/i)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add regression test" })).not.toBeInTheDocument();
  });

  it("shows a clear error when a cached thread was deleted", async () => {
    api.fetchThread.mockResolvedValue(detail);
    const first = render(<ThreadPane threadId={detail.id} />);
    await screen.findByText("Static demo hosting");
    first.unmount();

    clearThreadDetailCache();
    api.fetchThread.mockResolvedValue(null);
    render(<ThreadPane threadId={detail.id} />);
    expect(await screen.findByRole("alert")).toHaveTextContent(/could not load this thread/i);
  });

  it("leaves Details closed when a run starts working", async () => {
    const active = { ...run, status: "running", gate: undefined };
    api.fetchThread.mockResolvedValue({ ...detail, runs: [active] });

    render(<ThreadPane threadId={detail.id} />);
    expect(await screen.findByText("Building")).toBeInTheDocument();

    const details = document.querySelector("details.thread-details");
    expect(details).toBeTruthy();
    // Working used to force this open on every run; the reader's choice wins.
    expect((details as HTMLDetailsElement).open).toBe(false);
  });

  it("keeps Steps and Technical activity collapsed until asked", async () => {
    api.fetchThread.mockResolvedValue({
      ...detail,
      runs: [run],
      events: [
        ...detail.events,
        {
          id: "tool-1",
          card_id: detail.id,
          kind: "tool_call",
          author: "agent",
          text: "read dev.board",
          created_at: run.started_at,
          data: { name: "read" },
        },
        {
          id: "log-1",
          card_id: detail.id,
          kind: "log",
          author: "agent",
          text: "diagnostic line",
          created_at: run.started_at,
        },
      ],
    });
    const user = userEvent.setup();

    render(<ThreadPane threadId={detail.id} boardName="dev" />);
    await screen.findByText("Static demo hosting");

    const outer = document.querySelector("details.thread-details") as HTMLDetailsElement;
    await user.click(outer.querySelector("summary")!);

    const steps = await waitFor(() => {
      const node = document.querySelector('section[aria-label="Steps"] details') as HTMLDetailsElement;
      expect(node).toBeTruthy();
      return node;
    });
    const activity = document.querySelector(
      'section[aria-label="Technical activity"] details'
    ) as HTMLDetailsElement;

    // Both are openable but stay shut by default, so Details is scannable.
    expect(steps.open).toBe(false);
    expect(activity.open).toBe(false);

    await user.click(steps.querySelector("summary")!);
    expect(steps.open).toBe(true);
    await user.click(activity.querySelector("summary")!);
    expect(activity.open).toBe(true);

    // The chrome stays borderless text, not a boxed button.
    const summary = outer.querySelector(":scope > summary")!;
    expect(summary.className).not.toContain("border");
  });

  function createFiftyMessageThread(runs: RunRecord[] = []): ThreadDetail {
    const events = Array.from({ length: 50 }, (_, idx) => ({
      id: `perf-ev-${idx + 1}`,
      card_id: "perf-50",
      seq: idx + 1,
      kind: "assistant" as const,
      author: "claude-code",
      text: `### Step ${idx + 1}\n\nUpdated \`module_${idx + 1}.ts\` with memoized rendering.\n\n\`\`\`ts\nexport const value_${idx + 1} = ${idx + 1};\n\`\`\`\n\n- Verified output ${idx + 1}`,
      created_at: `2026-10-27T09:${String(Math.floor(idx / 60)).padStart(2, "0")}:${String(idx % 60).padStart(2, "0")}Z`,
    }));
    return {
      ...detail,
      id: "perf-50",
      card: { ...detail.card!, id: "perf-50", title: "Performance benchmark thread" },
      events,
      runs,
    };
  }

  it("skips Prose Markdown reparsing across keystrokes on a 50-message thread", async () => {
    const fixture = createFiftyMessageThread();
    api.fetchThread.mockResolvedValue(fixture);

    render(<ThreadPane threadId="perf-50" boardName="dev" />);
    expect(await screen.findByText("Step 50")).toBeInTheDocument();

    // Initial mount parses each of the 50 assistant messages once.
    expect(markdownStats.renderCount).toBe(50);
    expect(markdownStats.totalParseMs).toBeGreaterThan(0);

    markdownStats.reset();

    // Simulate 10 composer keystrokes; unchanged Prose cards must not re-render or reparse.
    const composer = screen.getByTestId("thread-composer");
    for (let i = 1; i <= 10; i++) {
      fireEvent.change(composer, { target: { value: "typing fast".slice(0, i) } });
    }

    expect(composer).toHaveValue("typing fas");
    expect(markdownStats.renderCount).toBe(0);
    expect(markdownStats.totalParseMs).toBe(0);
  });

  it("skips Prose Markdown reparsing during 1-second ticks and fallback backoff poll object replacements", async () => {
    vi.useFakeTimers();
    try {
      const activeRun: RunRecord = { ...run, id: "run_perf", thread_id: "perf-50", card_id: "perf-50", status: "running", gate: undefined };
      const fixture = createFiftyMessageThread([activeRun]);
      // Return freshly cloned event objects on every poll to match real fetchThread JSON parsing.
      api.fetchThread.mockImplementation(async () => structuredClone(fixture));

      render(<ThreadPane threadId="perf-50" boardName="dev" />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      expect(screen.getByText("Step 50")).toBeInTheDocument();
      expect(markdownStats.renderCount).toBe(50);

      markdownStats.reset();

      // Advance past multiple 1-second useElapsedSeconds ticks and fallback backoff polls (1500ms + 3000ms).
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5000);
      });

      // Confirm fallback polling actually executed and replaced thread objects at least twice.
      expect(api.fetchThread.mock.calls.length).toBeGreaterThanOrEqual(3);
      // Unchanged assistant cards must skip re-rendering and Markdown parsing completely.
      expect(markdownStats.renderCount).toBe(0);
      expect(markdownStats.totalParseMs).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("issues zero periodic fetchThread polls during an active run when SSE is healthy", async () => {
    vi.useFakeTimers();
    const OriginalEventSource = globalThis.EventSource;
    vi.stubGlobal("EventSource", MockEventSource);
    try {
      demo.isDemoMode.mockReturnValue(false);
      const activeRun: RunRecord = { ...run, status: "running", gate: undefined };
      const fixture: ThreadDetail = { ...detail, runs: [activeRun] };
      api.fetchThread.mockImplementation(async () => structuredClone(fixture));

      render(<ThreadPane threadId={detail.id} boardName="dev" />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      expect(MockEventSource.instances).toHaveLength(1);
      const es = MockEventSource.instances[0];

      // Initial load triggers 1 fetchThread; opening SSE triggers 1 onopen refreshSnapshot.
      expect(api.fetchThread).toHaveBeenCalledTimes(1);
      await act(async () => {
        es.emitOpen();
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(2);

      // Advancing 10 seconds with a healthy SSE stream must issue zero periodic polls.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10_000);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(2);

      // Run-lifecycle SSE events still trigger refreshSnapshot.
      await act(async () => {
        es.emitMessage({
          id: "ev-done",
          card_id: detail.id,
          kind: "run_completed",
          author: "agent",
          text: "Run completed",
          created_at: "2026-11-02T08:05:00Z",
        });
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(3);
    } finally {
      vi.stubGlobal("EventSource", OriginalEventSource);
      vi.useRealTimers();
    }
  });

  it("pauses fallback polling while the tab is hidden and reconciles once when visible", async () => {
    vi.useFakeTimers();
    const OriginalEventSource = globalThis.EventSource;
    vi.stubGlobal("EventSource", MockEventSource);
    try {
      demo.isDemoMode.mockReturnValue(false);
      const activeRun: RunRecord = { ...run, status: "running", gate: undefined };
      const fixture: ThreadDetail = { ...detail, runs: [activeRun] };
      api.fetchThread.mockImplementation(async () => structuredClone(fixture));

      setDocumentHidden(true);
      render(<ThreadPane threadId={detail.id} boardName="dev" />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      expect(MockEventSource.instances).toHaveLength(1);
      const es = MockEventSource.instances[0];
      await act(async () => {
        es.emitError();
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(1);

      // While document.hidden is true, advancing timers must produce zero polls.
      await act(async () => {
        await vi.advanceTimersByTimeAsync(15_000);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(1);

      // Returning the tab to the foreground with unhealthy SSE triggers a single reconciliation.
      await act(async () => {
        setDocumentHidden(false);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(2);

      // If SSE recovers, hiding and showing the tab again must not trigger an extra reconciliation.
      await act(async () => {
        es.emitOpen();
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(3);

      await act(async () => {
        setDocumentHidden(true);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(5_000);
        setDocumentHidden(false);
        document.dispatchEvent(new Event("visibilitychange"));
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(3);
    } finally {
      setDocumentHidden(false);
      vi.stubGlobal("EventSource", OriginalEventSource);
      vi.useRealTimers();
    }
  });

  it("falls back to exponential backoff polling on SSE error and stops on reconnect", async () => {
    vi.useFakeTimers();
    const OriginalEventSource = globalThis.EventSource;
    vi.stubGlobal("EventSource", MockEventSource);
    try {
      demo.isDemoMode.mockReturnValue(false);
      const activeRun: RunRecord = { ...run, status: "running", gate: undefined };
      const fixture: ThreadDetail = { ...detail, runs: [activeRun] };
      api.fetchThread.mockImplementation(async () => structuredClone(fixture));

      render(<ThreadPane threadId={detail.id} boardName="dev" />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });

      const es = MockEventSource.instances[0];
      await act(async () => {
        es.emitOpen();
        await vi.advanceTimersByTimeAsync(10);
      });
      // 1 initial load + 1 onopen refresh
      expect(api.fetchThread).toHaveBeenCalledTimes(2);

      // Simulate SSE drop; fallback polling should start with 1500ms -> 3000ms -> 6000ms backoff.
      await act(async () => {
        es.emitError();
      });

      await act(async () => {
        await vi.advanceTimersByTimeAsync(1400);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(2);

      // 1500ms: 1st fallback poll
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(3);

      // Next delay is 3000ms: no poll at +2900ms, poll at +3000ms
      await act(async () => {
        await vi.advanceTimersByTimeAsync(2900);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(3);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(4);

      // Next delay is 6000ms: no poll at +5900ms, poll at +6000ms
      await act(async () => {
        await vi.advanceTimersByTimeAsync(5900);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(4);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(5);

      // Reconnecting triggers one onopen refreshSnapshot and immediately stops polling.
      await act(async () => {
        es.emitOpen();
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(6);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(30_000);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(6);

      // A subsequent SSE error resets the backoff delay back to 1500ms.
      await act(async () => {
        es.emitError();
      });
      await act(async () => {
        await vi.advanceTimersByTimeAsync(1500);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(7);
    } finally {
      vi.stubGlobal("EventSource", OriginalEventSource);
      vi.useRealTimers();
    }
  });

  it("falls back to visible polling if EventSource setup throws", async () => {
    vi.useFakeTimers();
    const OriginalEventSource = globalThis.EventSource;
    vi.stubGlobal(
      "EventSource",
      class ThrowingEventSource {
        constructor() {
          throw new Error("SSE unavailable");
        }
      }
    );
    try {
      demo.isDemoMode.mockReturnValue(false);
      const activeRun: RunRecord = { ...run, status: "running", gate: undefined };
      const fixture: ThreadDetail = { ...detail, runs: [activeRun] };
      api.fetchThread.mockImplementation(async () => structuredClone(fixture));

      render(<ThreadPane threadId={detail.id} boardName="dev" />);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(10);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(1);

      await act(async () => {
        await vi.advanceTimersByTimeAsync(1500);
      });
      expect(api.fetchThread).toHaveBeenCalledTimes(2);
    } finally {
      vi.stubGlobal("EventSource", OriginalEventSource);
      vi.useRealTimers();
    }
  });

});
