import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CardForm } from "./CardForm";
import { SprintView } from "./SprintView";
import { OrchestrateView } from "./OrchestrateView";
import { HistoryView } from "./HistoryView";

const apiMocks = vi.hoisted(() => ({
  connectWs: vi.fn(() => () => {}),
  fetchProviders: vi.fn(async () => []),
  fetchRoles: vi.fn(async () => []),
  startSprint: vi.fn(),
  endSprint: vi.fn(),
  cardPlanAndRun: vi.fn(),
  approveBundle: vi.fn(),
  assignCommitToAgent: vi.fn(),
  fetchAgentsList: vi.fn(async () => ({ agents: [] })),
  fetchBundles: vi.fn(async () => ({ bundles: [] })),
  fetchCommitDiff: vi.fn(async () => ({
    sha: "abc123456789",
    message: "feat: sample commit",
    additions: 10,
    deletions: 2,
    files_changed: ["src/main.rs"],
    diff: "+added line\n-removed line",
  })),
  fetchGitCommits: vi.fn(async () => ({
    branch: "master",
    branches: ["master"],
    commits: [
      {
        sha: "abc123456789",
        short_sha: "abc1234",
        subject: "feat: sample commit",
        author: "Dev",
        date: "2026-12-20T00:00:00Z",
        files_changed: ["src/main.rs"],
        insertions: 10,
        deletions: 2,
      },
    ],
  })),
  fetchHistory: vi.fn(async () => []),
  fetchSessions: vi.fn(async () => []),
  rejectBundle: vi.fn(),
  scanBundles: vi.fn(),
  sealBundle: vi.fn(),
}));

vi.mock("../lib/api", () => apiMocks);

describe("Migrated modal and drawer accessibility", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  it("CardForm focuses the title input via initialFocusRef, sets inert background, and closes on Escape", () => {
    const onCancel = vi.fn();
    const { container } = render(
      <CardForm
        columns={[{ id: "todo", name: "To Do" }]}
        onSave={vi.fn()}
        onCancel={onCancel}
      />
    );

    const dialog = screen.getByRole("dialog", { name: "New card" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(container).toHaveAttribute("inert");
    expect(screen.getByLabelText("Card title")).toHaveFocus();

    fireEvent.keyDown(document, { key: "Escape" });
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("SprintView StartSprintModal blocks Escape while busy and closes on Escape when idle", async () => {
    const user = userEvent.setup();
    let resolveStart!: (ok: boolean) => void;
    apiMocks.startSprint.mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          resolveStart = resolve;
        })
    );

    const { container } = render(
      <SprintView
        board={{ title: "dev", columns: [], cards: [] }}
        sprints={[]}
        onSprintChanged={vi.fn()}
        onEditCard={vi.fn()}
      />
    );

    const trigger = screen.getByRole("button", { name: "Start a sprint" });
    await user.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "Start a sprint" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog.parentElement).toHaveClass("bark-dialog-scrim-top");
    expect(container).toHaveAttribute("inert");
    expect(screen.getByPlaceholderText("sprint-15")).toHaveFocus();

    await user.type(screen.getByPlaceholderText("sprint-15"), "sprint-99");
    await user.click(within(dialog).getByRole("button", { name: "Start sprint" }));

    // While busy, Escape must not close the dialog.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("dialog", { name: "Start a sprint" })).toBeInTheDocument();

    // Resolve as failed so modal stays open and becomes idle again.
    resolveStart(false);
    await screen.findByText(/Could not start that sprint/i);

    // Once idle, Escape dismisses and restores focus to trigger.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Start a sprint" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("OrchestrateView RegisterAgentModal blocks Escape while busy and dismisses when idle", async () => {
    const user = userEvent.setup();
    let resolvePost!: (res: any) => void;

    vi.spyOn(window, "fetch").mockImplementation((input: any, init?: RequestInit) => {
      const url = String(input);
      if (url === "/api/agents" && init?.method === "POST") {
        return new Promise((resolve) => {
          resolvePost = resolve;
        }) as any;
      }
      return Promise.resolve({
        ok: true,
        json: async () => ({ agents: [], tasks: [], cycles: [] }),
      }) as any;
    });

    const { container } = render(<OrchestrateView boardName="dev" />);

    const trigger = await screen.findByRole("button", { name: /Register agent/i });
    await user.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "Register agent" });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(dialog.parentElement).toHaveClass("bark-dialog-scrim-top");
    expect(container).toHaveAttribute("inert");
    expect(screen.getByPlaceholderText("reviewer-2")).toHaveFocus();

    await user.type(screen.getByPlaceholderText("reviewer-2"), "agent-1");
    await user.type(screen.getByPlaceholderText("Reviewer 2"), "Agent One");
    await user.click(within(dialog).getByRole("button", { name: "Register" }));

    // While busy, Escape is blocked.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("dialog", { name: "Register agent" })).toBeInTheDocument();

    resolvePost({ ok: false, json: async () => ({ error: "Duplicate agent" }) });
    await screen.findByText("Duplicate agent");

    // Once idle, Escape dismisses and restores focus.
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Register agent" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("HistoryView closes only the stacked Assign modal on Escape while keeping Commit diff drawer open", async () => {
    const user = userEvent.setup();
    render(<HistoryView board={null} boardName="dev" />);

    // Open Commit diff drawer by clicking the commit row.
    const commitBtn = await screen.findByText(/sample commit/i);
    await user.click(commitBtn);

    const drawer = await screen.findByRole("dialog", { name: "Commit diff" });
    expect(drawer).toHaveAttribute("aria-modal", "true");
    expect(drawer.parentElement).toHaveClass("bark-dialog-scrim-drawer");

    // Open stacked Assign-to-agent modal from inside the Commit diff drawer.
    const assignBtn = within(drawer).getByRole("button", { name: /Assign/i });
    await user.click(assignBtn);

    const assignModal = await screen.findByRole("dialog", { name: "Assign to agent" });
    expect(assignModal).toHaveAttribute("aria-modal", "true");
    expect(assignModal).toHaveAttribute("aria-labelledby");

    // First Escape closes only the topmost Assign modal; Commit diff drawer remains open.
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Assign to agent" })).not.toBeInTheDocument()
    );
    expect(screen.getByRole("dialog", { name: "Commit diff" })).toBeInTheDocument();
    expect(assignBtn).toHaveFocus();

    // Second Escape closes the Commit diff drawer.
    fireEvent.keyDown(document, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Commit diff" })).not.toBeInTheDocument()
    );
  });
});
