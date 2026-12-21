import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ProjectNavbar } from "./ProjectNavbar";

const navigateMock = vi.fn();
vi.mock("../lib/hashnav", () => ({ navigate: (...args: unknown[]) => navigateMock(...args) }));
vi.mock("../lib/api", () => ({
  openInEditor: vi.fn(async () => true),
  fetchReviewQueue: vi.fn(async () => ({ items: [] })),
  fetchGitStatus: vi.fn(async () => null),
  runProjectCommand: vi.fn(async () => ({ exit_code: 0, stdout: "", stderr: "" })),
}));
vi.mock("../lib/drafts", () => ({ readLocal: () => null, writeLocal: vi.fn() }));
vi.mock("../lib/inbuiltBrowser", () => ({ openInbuiltBrowser: vi.fn() }));
vi.mock("../lib/desktop", () => ({
  isDesktop: () => true,
  isMac: () => true,
  switchProject: vi.fn(async () => null),
  openTerminal: vi.fn(async () => true),
  revealProject: vi.fn(async () => true),
  projectDisplayName: (name?: string | null, path?: string | null) => name || path || "project",
  currentProject: vi.fn(async () => null),
  recentProjects: vi.fn(async () => []),
}));

function mockNarrowViewport(matches: boolean) {
  Object.defineProperty(window, "matchMedia", {
    writable: true,
    configurable: true,
    value: vi.fn().mockImplementation((query: string) => ({
      matches,
      media: query,
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  });
}

afterEach(() => {
  vi.clearAllMocks();
  delete (window as { matchMedia?: unknown }).matchMedia;
});

const base = {
  projectName: "barkcli",
  projectRoot: "/work/barkcli",
  boardName: "dev",
  currentRoute: "chat" as const,
  onOpenProject: vi.fn(),
  onNewThread: vi.fn(),
};

describe("ProjectNavbar scope", () => {
  it("keeps global surfaces project-free and leaves navigation to the left rail", () => {
    render(<ProjectNavbar {...base} scope="global" />);

    // The project switcher used to live in the top bar; it must be gone here.
    expect(screen.queryByTitle("Switch project (⌘1…)")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /barkcli/ })).not.toBeInTheDocument();

    // Navigation is the rail's job: no tab strip, no duplicate Projects button.
    expect(screen.queryByRole("navigation", { name: "Global navigation" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Threads/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /Review/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Projects" })).not.toBeInTheDocument();

    // The header still names the scope it speaks for.
    expect(screen.getByText("Threads")).toBeInTheDocument();
    expect(screen.getByText("Every project's threads")).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Project tools" })).not.toBeInTheDocument();
    // Project-scoped git and editor controls are not part of a global surface.
    expect(screen.queryByTitle(/Git branch:/)).not.toBeInTheDocument();
    expect(screen.queryByText("Open in VS Code")).not.toBeInTheDocument();
  });

  it("moves the project switcher into the top bar for project tools", () => {
    render(<ProjectNavbar {...base} currentRoute="board" scope="project" />);

    // Project tools keep the switcher, so branch and counts follow the choice.
    expect(screen.getByTitle("Switch project (⌘1…)")).toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Project tools" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Global navigation" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open project tools" })).not.toBeInTheDocument();
    // Project tools still own their git/editor affordances.
    const gitButton = screen.getByRole("button", { name: /master\s+Clean/ });
    expect(gitButton).toBeInTheDocument();
    expect(gitButton).toHaveAccessibleName("master Clean");
    expect(gitButton).toHaveAccessibleDescription("Git branch and sync status");
    expect(within(gitButton).getByText("•")).toHaveAttribute("aria-hidden", "true");
    expect(screen.getByText("Open in VS Code")).toBeInTheDocument();
  });

  it("includes visible branch name and modified count in the git status button accessible name", () => {
    render(
      <ProjectNavbar
        {...base}
        currentRoute="board"
        scope="project"
        project={{
          name: "barkcli",
          root: "/work/barkcli",
          git: { branch: "feat/a11y", clean: false, ahead: 1, behind: 0, changes: 3 },
        } as any}
      />
    );

    const gitButton = screen.getByRole("button", { name: /feat\/a11y\s+3 modified/ });
    expect(gitButton).toHaveAccessibleName("feat/a11y 3 modified");
    expect(gitButton).toHaveAccessibleDescription("Git branch and sync status");
  });

  it("opens Project tools in an AccessibleDialog drawer below 768px and restores focus on Escape", async () => {
    mockNarrowViewport(true);
    const user = userEvent.setup();

    render(<ProjectNavbar {...base} currentRoute="board" scope="project" cardsCount={5} agentsCount={2} />);

    const trigger = screen.getByRole("button", { name: "Open project tools" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveAttribute("aria-controls", "project-tools-drawer");

    await user.click(trigger);

    expect(trigger).toHaveAttribute("aria-expanded", "true");
    const dialog = screen.getByRole("dialog", { name: "Project tools" });
    expect(dialog).toHaveAttribute("aria-modal", "true");

    const nav = within(dialog).getByRole("navigation", { name: "Project tools" });
    expect(within(nav).getAllByRole("button")).toHaveLength(7);

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Project tools" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();

    // Selecting a tool closes the drawer and navigates
    await user.click(trigger);
    await user.click(within(screen.getByRole("dialog", { name: "Project tools" })).getByRole("button", { name: /Skills/ }));
    expect(navigateMock).toHaveBeenCalledWith("skills");
    expect(screen.queryByRole("dialog", { name: "Project tools" })).not.toBeInTheDocument();
  });
});
