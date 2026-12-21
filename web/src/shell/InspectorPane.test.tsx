import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { Card, ThreadEvent } from "../lib/types";
import { InspectorPane } from "./InspectorPane";

const {
  fetchTaskDiff,
  evalSession,
  fetchOrchestra,
  approveOrchestraPlan,
  createOrchestraPlan,
  dispatchOrchestraPlan,
  fetchReview,
  fetchReceipt,
  verifyReceipt,
  markReviewViewed,
  addReviewComment,
  resolveReviewComment,
  deleteReviewComment,
  requestRunChanges,
  askAboutRun,
  openInEditor,
  mergeRun,
  fetchAgentProfiles,
  startThreadRun,
  fetchProject,
  runChecks,
  runProjectCommand,
} = vi.hoisted(() => ({
  fetchTaskDiff: vi.fn(),
  evalSession: vi.fn(),
  fetchOrchestra: vi.fn(),
  approveOrchestraPlan: vi.fn(),
  createOrchestraPlan: vi.fn(),
  dispatchOrchestraPlan: vi.fn(),
  fetchReview: vi.fn(),
  fetchReceipt: vi.fn(),
  verifyReceipt: vi.fn(),
  markReviewViewed: vi.fn(),
  addReviewComment: vi.fn(),
  resolveReviewComment: vi.fn(),
  deleteReviewComment: vi.fn(),
  requestRunChanges: vi.fn(),
  askAboutRun: vi.fn(),
  openInEditor: vi.fn(),
  mergeRun: vi.fn(),
  fetchAgentProfiles: vi.fn(async () => [] as any[]),
  startThreadRun: vi.fn(),
  fetchProject: vi.fn(async () => null),
  runChecks: vi.fn(),
  runProjectCommand: vi.fn(async () => ({ stdout: "", stderr: "", exit_code: 0 })),
}));

vi.mock("../lib/api", () => ({
  fetchTaskDiff,
  evalSession,
  fetchOrchestra,
  approveOrchestraPlan,
  createOrchestraPlan,
  dispatchOrchestraPlan,
  fetchReview,
  fetchReceipt,
  verifyReceipt,
  markReviewViewed,
  addReviewComment,
  resolveReviewComment,
  deleteReviewComment,
  requestRunChanges,
  askAboutRun,
  openInEditor,
  mergeRun,
  fetchAgentProfiles,
  startThreadRun,
  fetchProject,
  runChecks,
  runProjectCommand,
  fetchDevServers: vi.fn(async () => []),
}));

const card: Card = {
  id: "demo-mode",
  title: "Static demo hosting",
  column: "doing",
  description: "Make the static demo a real product surface.",
  priority: "high",
  labels: ["web", "demo"],
  checklist: [],
  comments: [],
  attachments: [],
  links: [],
  acceptance_criteria: ["A refresh keeps board edits"],
  pinned: false,
  created_at: "2026-10-27T08:00:00Z",
  updated_at: "2026-10-27T11:00:00Z",
};

fetchOrchestra.mockResolvedValue(null);
fetchReview.mockResolvedValue(null);
fetchReceipt.mockResolvedValue(null);

const events: ThreadEvent[] = [
  {
    id: "plan",
    card_id: card.id,
    kind: "plan_proposed",
    author: "scrum-master-1",
    text: "A plan",
    created_at: "2026-10-27T09:00:00Z",
    data: {
      rationale: "Three slices keep the local write path honest.",
      children: [
        { title: "Demo store", description: "Persist writes", effort: 2, priority: "high" },
        { title: "Fixtures", effort: 3, priority: "medium" },
      ],
    },
  },
  {
    id: "task",
    card_id: card.id,
    kind: "task_spawned",
    author: "opencode-1",
    text: "Worker running",
    created_at: "2026-10-27T09:30:00Z",
    data: { task_id: "task-demo-mode", branch: "bark/static-demo-host" },
  },
  {
    id: "gate",
    card_id: card.id,
    kind: "gate",
    author: "merge-train",
    text: "Acceptance gate passed.",
    created_at: "2026-10-27T10:00:00Z",
    data: { passed: true, command: "npm run test", output: "51 passed" },
  },
];

describe("InspectorPane", () => {
  beforeEach(() => {
    window.history.replaceState({}, "", "/");
  });

  it("opens on the plan, then loads the diff for the current task", async () => {
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "bark/static-demo-host",
      files: ["web/src/demo.ts"],
      diff: "diff --git a/web/src/demo.ts b/web/src/demo.ts\n--- a/web/src/demo.ts\n+++ b/web/src/demo.ts\n@@ -1 +1,2 @@\n-old\n+new\n+line\n",
    });
    const user = userEvent.setup();

    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    expect(screen.getByRole("tab", { name: /Plan/ })).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("tab", { name: /Changes/ }));

    expect(await screen.findByText("bark/static-demo-host")).toBeInTheDocument();
    await waitFor(() => expect(fetchTaskDiff).toHaveBeenCalledWith("task-demo-mode"));
    expect(
      screen.getByRole("navigation", { name: "Changed files" })
    ).toHaveTextContent("web/src/demo.ts");
    expect(screen.getByText("+2")).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: /Changes/ })).toHaveAttribute("aria-selected", "true");
  });

  it("keeps the plan in the thread and reports truthful check state", async () => {
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "bark/static-demo-host",
      files: [],
      diff: "",
    });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    expect(
      screen.getByText(/Review and approve the current plan in the thread/)
    ).toBeInTheDocument();
    await user.click(screen.getByText("Team & advanced planning"));
    expect(screen.getByText("Three slices keep the local write path honest.")).toBeInTheDocument();
    expect(screen.getByText("Demo store")).toBeInTheDocument();
    expect(screen.getByText("A refresh keeps board edits")).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /Checks/ }));
    expect(
      within(screen.getByRole("tabpanel")).getByText("Not verified")
    ).toBeInTheDocument();
    expect(
      screen.getByText(/No build has run yet. Checks become available/)
    ).toBeInTheDocument();
  });

  it("shows the receipt empty state when the card has no merge receipt", async () => {
    fetchReceipt.mockResolvedValue(null);
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "",
      files: [],
      diff: "",
    });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    await user.click(screen.getByText("Evidence & tools"));
    await user.click(screen.getByRole("button", { name: "Evidence" }));
    expect(await screen.findByText(/No receipt yet/)).toBeInTheDocument();
    expect(fetchReceipt).toHaveBeenCalledWith("demo-mode");
  });

  it("closes the workbench from its header", async () => {
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "",
      files: [],
      diff: "",
    });
    const onClose = vi.fn();
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={onClose} />);

    await user.click(screen.getByRole("button", { name: "Close surfaces" }));
    expect(onClose).toHaveBeenCalled();
  });

  it("delegates a board card to a real agent profile with its skills", async () => {
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "",
      files: [],
      diff: "",
    });
    fetchAgentProfiles.mockResolvedValue([
      {
        id: "builder-one",
        name: "Builder One",
        role: "builder",
        provider: "opencode",
        model: "anthropic/claude-opus-4-5",
        capacity: 1,
        permission_mode: "auto",
        skills: ["implementation", "testing"],
        memory_scope: "project",
        status: "active",
      },
    ]);
    startThreadRun.mockResolvedValue({
      id: "run_new",
      thread_id: card.id,
      card_id: card.id,
      provider: "opencode",
      status: "running",
    });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    await user.click(screen.getByText("Team & advanced planning"));
    await waitFor(() => expect(screen.getByLabelText("Delegate to agent")).toBeTruthy());
    await user.type(screen.getByPlaceholderText(/Optional instruction for this card/), "Keep the diff small");
    await user.click(screen.getByRole("button", { name: /Delegate to agent/i }));

    await waitFor(() =>
      expect(startThreadRun).toHaveBeenCalledWith(card.id, {
        agent_id: "builder-one",
        provider: "opencode",
        model: "anthropic/claude-opus-4-5",
        role: "builder",
        prompt: "Keep the diff small",
        skills: ["implementation", "testing"],
      })
    );
    expect(await screen.findByText(/Delegated as Builder One/)).toBeInTheDocument();
  });

  it("renders multi-tab bar with close buttons and floating selection menu on plus button", async () => {
    fetchTaskDiff.mockResolvedValue({
      task_id: "task-demo-mode",
      branch: "",
      files: [],
      diff: "",
    });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    // Check open tabs with close buttons
    const planTab = screen.getByRole("tab", { name: /Plan/i });
    expect(planTab).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Close Plan tab" })).toBeInTheDocument();

    // Click "+" button to open floating surface selection menu
    const plusBtn = screen.getByRole("button", { name: "Open a surface" });
    const tablist = screen.getByRole("tablist", { name: "Workbench tabs" });
    // Tabs scroll; the plus is pinned outside them and leaves no scrollbar behind.
    expect(tablist).toHaveClass("no-scrollbar");
    expect(tablist).not.toContainElement(plusBtn);
    await user.click(plusBtn);

    // Verify all 8 options in floating menu
    const menu = within(screen.getByRole("menu", { name: "Surfaces menu" }));
    expect(menu.getByRole("menuitem", { name: /^Browser/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Terminal/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Files/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Diff/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Evidence/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Checks/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Device/i })).toBeInTheDocument();
    expect(menu.getByRole("menuitem", { name: /^Plan/i })).toBeInTheDocument();

    // Clicking Browser opens Browser surface tab
    await user.click(menu.getByRole("menuitem", { name: /^Browser/i }));
    expect(screen.getByRole("tab", { name: /^Browser/i })).toBeInTheDocument();
    expect(screen.getByPlaceholderText(/Search or enter URL/i)).toBeInTheDocument();

    // Close Browser tab via toolbar close button outside tablist
    const closeBrowserBtn = screen.getByRole("button", { name: "Close Browser tab" });
    expect(tablist).not.toContainElement(closeBrowserBtn);
    await user.click(closeBrowserBtn);
    expect(screen.queryByRole("tab", { name: /^Browser/i })).not.toBeInTheDocument();
  });

  it("supports arrow-key tab navigation, Delete to close tabs, and surfaces menu keyboard dismissal", async () => {
    fetchTaskDiff.mockResolvedValue({ task_id: "t", branch: "", files: [], diff: "" });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    const planTab = screen.getByRole("tab", { name: /Plan/i });
    const changesTab = screen.getByRole("tab", { name: /Changes/i });
    expect(planTab).toHaveAttribute("tabindex", "0");
    expect(changesTab).toHaveAttribute("tabindex", "-1");
    expect(planTab.querySelector("button")).toBeNull();

    planTab.focus();
    await user.keyboard("{ArrowRight}");
    expect(changesTab).toHaveFocus();

    // Delete closes the focused tab
    await user.keyboard("{Delete}");
    expect(screen.queryByRole("tab", { name: /Changes/i })).not.toBeInTheDocument();

    // Surfaces menu arrow navigation and Escape focus restoration
    const plusBtn = screen.getByRole("button", { name: "Open a surface" });
    await user.click(plusBtn);
    const browserItem = screen.getByRole("menuitem", { name: /^Browser/i });
    const terminalItem = screen.getByRole("menuitem", { name: /^Terminal/i });
    expect(browserItem).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(terminalItem).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Surfaces menu" })).not.toBeInTheDocument();
    expect(plusBtn).toHaveFocus();
  });

  it("browser opens on the start page and walks history", async () => {
    fetchTaskDiff.mockResolvedValue({ task_id: "t", branch: "", files: [], diff: "" });
    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: "Open a surface" }));
    await user.click(within(screen.getByRole("menu", { name: "Surfaces menu" })).getByRole("menuitem", { name: /^Browser/i }));
    // No invented default page: the start page shows until a URL is chosen.
    expect(screen.queryByTitle("Surface browser preview")).toBeNull();
    expect(screen.getByText("No preview yet")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /^localhost:8080$/ }));
    const input = screen.getByLabelText("Browser URL");
    await user.clear(input);
    await user.type(input, "localhost:3000{enter}");
    const frame = () => screen.getByTitle("Surface browser preview") as HTMLIFrameElement;
    expect(frame().src).toContain("localhost:3000");
    await user.click(screen.getByRole("button", { name: "Back" }));
    expect(frame().src).toContain("localhost:8080");
  });

  it("opens workspace files via keyboard Enter/Space without nesting an Open button", async () => {
    fetchTaskDiff.mockResolvedValue({ task_id: "t", branch: "", files: [], diff: "" });
    runProjectCommand.mockResolvedValueOnce({
      stdout: "web/src/components/InteractiveRow.tsx\nweb/src/components/ClosableTab.tsx\n",
      stderr: "",
      exit_code: 0,
    });
    openInEditor.mockClear();

    const user = userEvent.setup();
    render(<InspectorPane card={card} events={events} onClose={vi.fn()} />);

    // Open Files tab from the + surface menu
    await user.click(screen.getByRole("button", { name: "Open a surface" }));
    await user.click(
      within(screen.getByRole("menu", { name: "Surfaces menu" })).getByRole("menuitem", {
        name: /^Files/i,
      })
    );

    const fileBtn = await screen.findByRole("button", {
      name: /web\/src\/components\/InteractiveRow\.tsx/i,
    });
    expect(fileBtn.tagName).toBe("BUTTON");
    // Decorative "Open" badge must be aria-hidden and NOT a nested button
    expect(fileBtn.querySelector("button")).toBeNull();
    const decorativeOpen = fileBtn.querySelector('[aria-hidden="true"]');
    expect(decorativeOpen).not.toBeNull();

    fileBtn.focus();
    await user.keyboard("{Enter}");
    expect(openInEditor).toHaveBeenCalledWith("web/src/components/InteractiveRow.tsx");

    await user.keyboard(" ");
    expect(openInEditor).toHaveBeenCalledTimes(2);
  });
});
