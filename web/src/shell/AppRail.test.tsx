import React from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AppRail } from "./AppRail";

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

    const docsBtn = screen.getByRole("button", { name: "Documentation and guides" });
    const searchBtn = screen.getByRole("button", { name: "Search or command" });
    const usageBtn = screen.getByRole("button", { name: "Usage and limits" });
    const settingsBtn = screen.getByRole("button", { name: "Settings" });

    expect(docsBtn).toBeInTheDocument();
    expect(searchBtn).toBeInTheDocument();
    expect(usageBtn).toBeInTheDocument();
    expect(settingsBtn).toBeInTheDocument();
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
});
