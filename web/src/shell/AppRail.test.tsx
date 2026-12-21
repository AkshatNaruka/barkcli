import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AppRail } from "./AppRail";
import { ThemeProvider } from "../lib/theme";

const availableProjects = vi.fn(async () => [] as { name: string; path: string }[]);
const recentProjects = vi.fn(async () => [] as { name: string; path: string }[]);
const projectSummaries = vi.fn(async () => []);

vi.mock("../lib/desktop", () => ({
  isDesktop: () => true,
  currentProject: vi.fn(async () => ({ name: "test", path: "/test" })),
  availableProjects: () => availableProjects(),
  recentProjects: () => recentProjects(),
  openProjectDialog: vi.fn(),
  switchProject: vi.fn(),
  projectSummaries: () => projectSummaries(),
  isScratchPath: (path?: string | null) => /(?:^|\/)\.barkcli\/scratch\/?$/.test(path || ""),
}));

beforeEach(() => {
  vi.clearAllMocks();
  localStorage.clear();
  availableProjects.mockResolvedValue([]);
  recentProjects.mockResolvedValue([]);
  projectSummaries.mockResolvedValue([]);
});

describe("AppRail footer buttons", () => {  it("renders the 4 global footer buttons and dispatches global commands", async () => {
    const onCommand = vi.fn();
    const onNavigate = vi.fn();
    const user = userEvent.setup();

    render(
      <AppRail
        surface="chat"
        onNavigate={onNavigate}
        onCommand={onCommand}
        onAllProjects={vi.fn()}
        onOpenProject={vi.fn()}
        onNew={vi.fn()}
        projectRoot="/test"
      />
    );

    const docsBtn = screen.getByRole("button", { name: "Docs" });
    const searchBtn = screen.getByRole("button", { name: "Search" });
    const usageBtn = screen.getByRole("button", { name: "Usage" });
    const settingsBtn = screen.getByRole("button", { name: "Settings" });

    expect(docsBtn).toBeInTheDocument();
    expect(searchBtn).toBeInTheDocument();
    expect(usageBtn).toBeInTheDocument();
    expect(settingsBtn).toBeInTheDocument();
    expect(docsBtn).toHaveAccessibleDescription("Documentation and guides");
    expect(searchBtn).toHaveAccessibleDescription("Search or command");
    expect(usageBtn).toHaveAccessibleDescription("Usage and limits");
    expect(screen.queryByRole("button", { name: "Appearance" })).not.toBeInTheDocument();

    await user.click(docsBtn);
    expect(onCommand).toHaveBeenCalledWith("docs");

    await user.click(searchBtn);
    expect(onCommand).toHaveBeenCalledWith("command-palette");

    await user.click(usageBtn);
    expect(onCommand).toHaveBeenCalledWith("usage");

    await user.click(settingsBtn);
    expect(onCommand).toHaveBeenCalledWith("settings");
  });

  it("splits global surfaces from the project tools it scopes", () => {
    render(
      <AppRail
        surface="chat"
        onNavigate={vi.fn()}
        onCommand={vi.fn()}
        onAllProjects={vi.fn()}
        onOpenProject={vi.fn()}
        onNew={vi.fn()}
        projectName="barkcli"
        projectRoot="/work/barkcli"
        projectReady
      />
    );

    const globalNav = screen.getByRole("navigation", { name: "App destinations" });
    expect(within(globalNav).getByRole("button", { name: "Build" })).toBeInTheDocument();
    expect(within(globalNav).getByRole("button", { name: "Review" })).toBeInTheDocument();
    // Projects is a destination like any other, so it is customizable too.
    expect(within(globalNav).getByRole("button", { name: "Projects" })).toBeInTheDocument();
    // Project tools live in their own group, next to the project switcher.
    expect(within(globalNav).queryByRole("button", { name: "Board" })).not.toBeInTheDocument();
    expect(screen.getByRole("navigation", { name: "Project surfaces" })).toBeInTheDocument();
    expect(screen.getByTitle("barkcli — switch project")).toBeInTheDocument();
  });

  it("loads the project switcher via availableProjects without calling projectSummaries", async () => {
    const user = userEvent.setup();
    availableProjects.mockResolvedValue([
      { name: "barkcli", path: "/work/barkcli" },
      { name: "No project", path: "/Users/me/.barkcli/scratch" },
      { name: "other-app", path: "/work/other-app" },
    ]);

    render(
      <AppRail
        surface="chat"
        onNavigate={vi.fn()}
        onCommand={vi.fn()}
        onAllProjects={vi.fn()}
        onOpenProject={vi.fn()}
        onNew={vi.fn()}
        projectName="barkcli"
        projectRoot="/work/barkcli"
        projectReady
      />
    );

    await user.click(screen.getByTitle("barkcli — switch project"));

    await waitFor(() => expect(availableProjects).toHaveBeenCalledTimes(1));
    expect(projectSummaries).not.toHaveBeenCalled();
    expect(recentProjects).not.toHaveBeenCalled();

    const menu = screen.getByRole("menu", { name: "Projects" });
    expect(within(menu).getByText("other-app")).toBeInTheDocument();
    expect(within(menu).queryByText("No project")).not.toBeInTheDocument();
  });

  it("falls back to recentProjects when availableProjects returns empty", async () => {
    const user = userEvent.setup();
    availableProjects.mockResolvedValue([]);
    recentProjects.mockResolvedValue([
      { name: "fallback-repo", path: "/work/fallback-repo" },
      { name: "scratch", path: "/Users/me/.barkcli/scratch" },
    ]);

    render(
      <AppRail
        surface="chat"
        onNavigate={vi.fn()}
        onCommand={vi.fn()}
        onAllProjects={vi.fn()}
        onOpenProject={vi.fn()}
        onNew={vi.fn()}
        projectName="barkcli"
        projectRoot="/work/barkcli"
        projectReady
      />
    );

    await user.click(screen.getByTitle("barkcli — switch project"));

    await waitFor(() => expect(recentProjects).toHaveBeenCalledTimes(1));
    expect(availableProjects).toHaveBeenCalledTimes(1);
    expect(projectSummaries).not.toHaveBeenCalled();

    const menu = screen.getByRole("menu", { name: "Projects" });
    expect(within(menu).getByText("fallback-repo")).toBeInTheDocument();
    expect(within(menu).queryByText("scratch")).not.toBeInTheDocument();
  });

  it.each(["icons", "labels"] as const)(
    "aligns accessible names with visible labels and exposes badge counts via aria-describedby in %s mode",
    (railStyle) => {
      localStorage.setItem("barkcli-appearance-v1", JSON.stringify({ railStyle }));

      render(
        <ThemeProvider>
          <AppRail
            surface="chat"
            counts={{ chat: 1, board: 0, agents: 2, review: 5 }}
            onNavigate={vi.fn()}
            onCommand={vi.fn()}
            onAllProjects={vi.fn()}
            onOpenProject={vi.fn()}
            onNew={vi.fn()}
            projectRoot="/test"
          />
        </ThemeProvider>
      );

      const reviewBtn = screen.getByRole("button", { name: "Review" });
      expect(reviewBtn).toHaveAccessibleName("Review");
      expect(reviewBtn).toHaveAccessibleDescription("5 items");
      const reviewBadge = reviewBtn.querySelector(".app-rail-badge");
      expect(reviewBadge).toHaveAttribute("aria-hidden", "true");
      expect(reviewBadge).toHaveTextContent("5");

      const buildBtn = screen.getByRole("button", { name: "Build" });
      expect(buildBtn).toHaveAccessibleDescription("1 item");

      const projectsBtn = screen.getByRole("button", { name: "Projects" });
      expect(projectsBtn).not.toHaveAttribute("aria-describedby");

      const expectedLabelClass = railStyle === "labels" ? "app-rail-item-label" : "sr-only";
      for (const [label, desc] of [
        ["Docs", "Documentation and guides"],
        ["Search", "Search or command"],
        ["Usage", "Usage and limits"],
        ["Settings", ""],
      ] as const) {
        const btn = screen.getByRole("button", { name: label });
        expect(btn).toHaveAccessibleName(label);
        expect(btn.querySelector(`.${expectedLabelClass}`)).toHaveTextContent(label);
        if (desc) {
          expect(btn).toHaveAccessibleDescription(desc);
        }
      }
    }
  );
});
