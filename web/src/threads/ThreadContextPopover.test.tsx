import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ThreadContextPopover } from "./ThreadContextPopover";
import type { RunRecord } from "../lib/types";

vi.mock("../lib/api", () => ({
  openInEditor: vi.fn(async () => null),
  gitCommit: vi.fn(async () => null),
  gitPush: vi.fn(async () => null),
}));

vi.mock("../lib/desktop", () => ({
  openTerminal: vi.fn(),
  revealProject: vi.fn(),
  isDesktop: () => false,
}));

const sampleRuns: RunRecord[] = [
  {
    id: "run-1",
    thread_id: "thread-1",
    card_id: "card-1",
    ordinal: 1,
    title: "Attempt 1",
    provider: "opencode",
    status: "failed",
    permission_mode: "default",
    started_at: "2026-12-17T00:00:00Z",
    diff_stats: { files_changed: 1, insertions: 5, deletions: 2 },
    gate: { passed: false, command: "npm test" },
    usage: { input_tokens: 10, output_tokens: 20 },
  } as unknown as RunRecord,
];

describe("ThreadContextPopover keyboard accessibility", () => {
  it("activates PR status, past agent runs, and side chat rows with keyboard Enter and Space", async () => {
    const user = userEvent.setup();
    const onSelectSurface = vi.fn();

    render(
      <ThreadContextPopover
        threadId="thread-1"
        runs={sampleRuns}
        onClose={vi.fn()}
        onSelectSurface={onSelectSurface}
      />
    );

    // 1. PR status row
    const prRow = screen.getByRole("button", { name: /#34/i });
    expect(prRow.tagName).toBe("BUTTON");
    prRow.focus();
    await user.keyboard("{Enter}");
    expect(onSelectSurface).toHaveBeenCalledWith("gate");

    // 2. Past agent runs row (expand Previous agents first)
    onSelectSurface.mockClear();
    const prevAgentsToggle = screen.getByRole("button", { name: /Previous agents/i });
    await user.click(prevAgentsToggle);

    const attemptRow = screen.getByRole("button", { name: /Attempt 1/i });
    expect(attemptRow.tagName).toBe("BUTTON");
    attemptRow.focus();
    await user.keyboard(" ");
    expect(onSelectSurface).toHaveBeenCalledWith("gate");

    // 3. Side chats row
    onSelectSurface.mockClear();
    const sideChatRow = screen.getByRole("button", { name: /this sessions are r/i });
    expect(sideChatRow.tagName).toBe("BUTTON");
    sideChatRow.focus();
    await user.keyboard("{Enter}");
    expect(onSelectSurface).toHaveBeenCalledWith("plan");
  });
});
