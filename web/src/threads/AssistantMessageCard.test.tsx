import React from "react";
import { describe, it, expect, vi } from "vitest";
import { render, screen, fireEvent, act } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import {
  AssistantMessageCard,
  LiveAgentWorkingBubble,
  splitThinkingContent,
  formatBackendName,
} from "./AssistantMessageCard";
import type { ThreadEvent } from "../lib/types";

describe("AssistantMessageCard & LiveAgentWorkingBubble", () => {
  it("formats backend names correctly", () => {
    expect(formatBackendName("claude-code")).toBe("Claude Code");
    expect(formatBackendName("opencode")).toBe("OpenCode");
    expect(formatBackendName("codex")).toBe("OpenAI Codex");
    expect(formatBackendName("you")).toBe("Bark Agent");
    expect(formatBackendName("custom-agent")).toBe("Custom-agent");
  });

  it("splits thinking content properly", () => {
    const textWithThink = "<think>Analyzing user request...</think>Here is the solution.";
    const result = splitThinkingContent(textWithThink);
    expect(result.thinking).toBe("Analyzing user request...");
    expect(result.body).toBe("Here is the solution.");

    const textWithout = "Direct response without reasoning tags.";
    const result2 = splitThinkingContent(textWithout);
    expect(result2.thinking).toBeNull();
    expect(result2.body).toBe("Direct response without reasoning tags.");
  });

  it("renders LiveAgentWorkingBubble with waveform, status, elapsed seconds, and stop button", () => {
    const onStop = vi.fn();
    render(
      <LiveAgentWorkingBubble
        backend="opencode"
        statusText="Reading project structure…"
        elapsedSeconds={5}
        recentActivities={[
          { id: "1", label: "Read Cargo.toml", icon: "eye", color: "text-sky-400", time: "just now" },
        ]}
        onStop={onStop}
      />
    );

    expect(screen.getByText("OpenCode")).toBeInTheDocument();
    expect(screen.getAllByText("Reading project structure…").length).toBeGreaterThan(0);
    expect(screen.getByText(/Working for 0m 05s/)).toBeInTheDocument();
    expect(screen.getByText("Read Cargo.toml")).toBeInTheDocument();

    const stopButton = screen.getByRole("button", { name: /stop/i });
    expect(stopButton).toBeInTheDocument();
    fireEvent.click(stopButton);
    expect(onStop).toHaveBeenCalledTimes(1);
  });

  it("renders AssistantMessageCard progressively with dynamic streaming", () => {
    vi.useFakeTimers();
    try {
      const event: ThreadEvent = {
        id: "evt-1",
        card_id: "card-1",
        seq: 1,
        kind: "assistant_delta",
        author: "opencode",
        text: "Hello world!",
        created_at: new Date().toISOString(),
      };

      render(
        <AssistantMessageCard
          event={event}
          isStreaming={true}
          isLatest={true}
          copied={false}
          onCopy={vi.fn()}
        >
          {(text) => <span>{text}</span>}
        </AssistantMessageCard>
      );

      expect(screen.getByText("OpenCode")).toBeInTheDocument();
      expect(screen.getByText("Streaming…")).toBeInTheDocument();

      // Before 50ms, progressive timer has not fired yet
      act(() => {
        vi.advanceTimersByTime(20);
      });
      expect(screen.queryByText("Hello ")).not.toBeInTheDocument();

      // One 50ms tick types initial 6 letters progressively
      act(() => {
        vi.advanceTimersByTime(30);
      });
      expect(screen.getByText("Hello ", { normalizer: (text) => text })).toBeInTheDocument();

      // Next 50ms tick completes the remaining characters
      act(() => {
        vi.advanceTimersByTime(50);
      });
      expect(screen.getByText("Hello world!")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("renders Copy button when not streaming", () => {
    const onCopy = vi.fn();
    const event: ThreadEvent = {
      id: "evt-2",
      card_id: "card-1",
      seq: 2,
      kind: "assistant",
      author: "claude-code",
      text: "Task completed successfully.",
      created_at: new Date().toISOString(),
    };

    render(
      <AssistantMessageCard
        event={event}
        isStreaming={false}
        isLatest={false}
        copied={false}
        onCopy={onCopy}
      >
        {(text) => <span>{text}</span>}
      </AssistantMessageCard>
    );

    expect(screen.getByText("Claude Code")).toBeInTheDocument();
    expect(screen.getByText("Task completed successfully.")).toBeInTheDocument();
    const copyBtn = screen.getByRole("button", { name: /copy reply/i });
    fireEvent.click(copyBtn);
    expect(onCopy).toHaveBeenCalledTimes(1);
    expect(onCopy).toHaveBeenCalledWith("evt-2", "Task completed successfully.");
  });

  it("skips re-renders when event reference is replaced with identical fields or onScrollToBottom changes", () => {
    const onCopy = vi.fn();
    const renderChildren = vi.fn((text: string) => <span>{text}</span>);
    const baseEvent: ThreadEvent = {
      id: "evt-memo-1",
      card_id: "card-1",
      seq: 10,
      kind: "assistant",
      author: "claude-code",
      text: "Stable assistant response.",
      created_at: "2026-10-27T09:30:00Z",
    };

    const { rerender } = render(
      <AssistantMessageCard
        event={baseEvent}
        isStreaming={false}
        isLatest={false}
        copied={false}
        onCopy={onCopy}
        onScrollToBottom={() => {}}
      >
        {renderChildren}
      </AssistantMessageCard>
    );

    expect(renderChildren).toHaveBeenCalledTimes(1);

    // Re-render with a brand new event object reference (as happens on 1.5s poll)
    // and a new onScrollToBottom closure, keeping all compared fields identical.
    rerender(
      <AssistantMessageCard
        event={{ ...baseEvent }}
        isStreaming={false}
        isLatest={false}
        copied={false}
        onCopy={onCopy}
        onScrollToBottom={() => {}}
      >
        {renderChildren}
      </AssistantMessageCard>
    );

    expect(renderChildren).toHaveBeenCalledTimes(1);

    // Updating event text should trigger a re-render and flush the updated text.
    rerender(
      <AssistantMessageCard
        event={{ ...baseEvent, text: "Updated assistant response." }}
        isStreaming={false}
        isLatest={false}
        copied={false}
        onCopy={onCopy}
        onScrollToBottom={() => {}}
      >
        {renderChildren}
      </AssistantMessageCard>
    );

    expect(renderChildren.mock.calls.length).toBeGreaterThan(1);
    expect(renderChildren).toHaveBeenLastCalledWith("Updated assistant response.");
    expect(screen.getByText("Updated assistant response.")).toBeInTheDocument();

    const callsBeforeCopy = renderChildren.mock.calls.length;

    // Updating copied state should also trigger a re-render.
    rerender(
      <AssistantMessageCard
        event={{ ...baseEvent, text: "Updated assistant response." }}
        isStreaming={false}
        isLatest={false}
        copied={true}
        onCopy={onCopy}
        onScrollToBottom={() => {}}
      >
        {renderChildren}
      </AssistantMessageCard>
    );

    expect(renderChildren).toHaveBeenCalledTimes(callsBeforeCopy + 1);
    expect(screen.getByText("Copied")).toBeInTheDocument();
  });

  it("renders Read aloud button and speaks when clicked if SpeechSynthesis is supported", () => {
    const speakMock = vi.fn();
    const cancelMock = vi.fn();
    (window as any).speechSynthesis = {
      speak: speakMock,
      cancel: cancelMock,
      getVoices: vi.fn().mockReturnValue([]),
    };
    (window as any).SpeechSynthesisUtterance = vi.fn().mockImplementation(function (this: any, text: string) {
      this.text = text;
    });

    const event: ThreadEvent = {
      id: "evt-tts-1",
      card_id: "card-1",
      seq: 3,
      kind: "assistant",
      author: "claude-code",
      text: "Here is your detailed answer.",
      created_at: new Date().toISOString(),
    };

    render(
      <AssistantMessageCard
        event={event}
        isStreaming={false}
        isLatest={false}
        copied={false}
        onCopy={vi.fn()}
      >
        {(text) => <span>{text}</span>}
      </AssistantMessageCard>
    );

    const speakBtn = screen.getByRole("button", { name: /read aloud/i });
    expect(speakBtn).toBeInTheDocument();
    fireEvent.click(speakBtn);
    expect(speakMock).toHaveBeenCalled();
  });

  it("renders live output preview when latestOutput is provided", () => {
    render(
      <LiveAgentWorkingBubble
        backend="claude"
        statusText="Running: cargo test"
        elapsedSeconds={12}
        latestCommand="cargo test --workspace"
        latestOutput="running 12 tests\ntest result: ok. 12 passed"
        recentActivities={[
          {
            id: "act-1",
            label: "Run cargo test --workspace",
            icon: "terminal",
            color: "text-warning",
            command: "cargo test --workspace",
            output: "running 12 tests\ntest result: ok. 12 passed",
          },
        ]}
      />
    );

    const preview = screen.getByTestId("live-output-preview");
    expect(preview).toBeInTheDocument();
    expect(screen.getByText("cargo test --workspace")).toBeInTheDocument();
    expect(screen.getByText(/running 12 tests/)).toBeInTheDocument();
  });

  it("allows toggling steps explorer and inspecting intermediate outputs in LiveAgentWorkingBubble", () => {
    const mockSteps: ThreadEvent[] = [
      {
        id: "step-1",
        card_id: "card-1",
        seq: 1,
        kind: "tool_call",
        author: "claude",
        text: "Ran cargo build",
        created_at: new Date().toISOString(),
        data: { name: "shell", input: { command: "cargo build" }, output: "Compiling barkcli v0.1.0..." },
      },
    ];

    render(
      <LiveAgentWorkingBubble
        backend="claude"
        statusText="Running: cargo build"
        elapsedSeconds={3}
        steps={mockSteps}
        stepCount={1}
      />
    );

    expect(screen.getByText("All steps (1)")).toBeInTheDocument();
    fireEvent.click(screen.getByText("All steps (1)"));
    expect(screen.getByText("Compiling barkcli v0.1.0...")).toBeInTheDocument();
  });

  it("exposes activity rows with output as expandable buttons and leaves outputless rows non-interactive", async () => {
    const user = userEvent.setup();
    render(
      <LiveAgentWorkingBubble
        backend="claude"
        statusText="Running checks"
        elapsedSeconds={8}
        recentActivities={[
          {
            id: "act-no-output",
            label: "Inspecting workspace",
            icon: "eye",
            color: "text-sky-400",
          },
          {
            id: "act-with-output",
            label: "Run vitest",
            icon: "terminal",
            color: "text-warning",
            command: "npm test",
            output: "All 12 tests passed",
          },
        ]}
      />
    );

    // Row without output must not be a button or create an empty tab stop
    expect(screen.queryByRole("button", { name: /Inspecting workspace/i })).toBeNull();
    expect(screen.getByText("Inspecting workspace").closest("button")).toBeNull();

    // Row with output is a native button with aria-expanded toggling on Enter and Space
    const activityBtn = screen.getByRole("button", { name: /Run vitest/i });
    expect(activityBtn.tagName).toBe("BUTTON");
    expect(activityBtn).toHaveAttribute("aria-expanded", "false");

    activityBtn.focus();
    await user.keyboard("{Enter}");
    expect(activityBtn).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByTestId("live-output-preview")).toHaveTextContent("All 12 tests passed");

    await user.keyboard(" ");
    expect(activityBtn).toHaveAttribute("aria-expanded", "false");
  });
});
