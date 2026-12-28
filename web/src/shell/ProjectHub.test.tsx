import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ProjectHub } from "./ProjectHub";

describe("ProjectHub", () => {
  beforeEach(() => window.history.replaceState({}, "", "/"));
  afterEach(() => vi.unstubAllGlobals());

  it("groups every project tool with a real description", () => {
    render(<ProjectHub projectName="barkcli" projectRoot="/Users/me/barkcli" boardName="dev" />);

    expect(screen.getByRole("heading", { name: "Project tools" })).toBeInTheDocument();
    expect(screen.getByText("Planning")).toBeInTheDocument();
    expect(screen.getByText("Agent setup")).toBeInTheDocument();
    expect(screen.getByText("History & maintenance")).toBeInTheDocument();
    expect(screen.getByText("Cards, columns, and gates.")).toBeInTheDocument();
    expect(screen.getByText("Instructions injected into every agent context.")).toBeInTheDocument();
    expect(screen.getByText("/Users/me/barkcli")).toBeInTheDocument();
  });

  it("filters by label and description", async () => {
    const user = userEvent.setup();
    render(<ProjectHub projectName="barkcli" projectRoot="/Users/me/barkcli" boardName="dev" />);

    await user.type(screen.getByLabelText("Search project tools"), "undo");
    expect(screen.getByText("Checkpoints")).toBeInTheDocument();
    expect(screen.queryByText("Rules")).not.toBeInTheDocument();

    await user.clear(screen.getByLabelText("Search project tools"));
    await user.type(screen.getByLabelText("Search project tools"), "nothing here");
    expect(screen.getByText(/No project tools match/)).toBeInTheDocument();
  });

  it("opens a tool route", async () => {
    const user = userEvent.setup();
    render(<ProjectHub projectName="barkcli" projectRoot="/Users/me/barkcli" boardName="dev" />);

    await user.click(screen.getByRole("button", { name: /Board/ }));
    expect(window.location.hash).toBe("#/board");
  });

  it("fetches /api/memory/stats once per board or project change and never calls /api/memory/facts or /api/memory", async () => {
    const requestedUrls: string[] = [];
    const mockFetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      requestedUrls.push(url);
      if (url.includes("/api/memory/stats")) {
        const stats = url.includes("name=sprint2")
          ? { total: 5, by_tier: { session: 5 }, facts: 0 }
          : { total: 12, by_tier: { project: 8, session: 4 }, facts: 7 };
        return new Response(JSON.stringify(stats), {
          status: 200,
          headers: { "Content-Type": "application/json" },
        });
      }
      return new Response("{}", {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    });
    vi.stubGlobal("fetch", mockFetch);

    const { rerender } = render(
      <ProjectHub projectName="barkcli" projectRoot="/Users/me/barkcli" boardName="dev" hideHeader />
    );

    await waitFor(() => {
      expect(screen.getByText("7 facts")).toBeInTheDocument();
    });

    const memoryRequests = requestedUrls.filter((u) => u.includes("/api/memory"));
    expect(memoryRequests).toEqual(["/api/memory/stats?name=dev"]);
    expect(requestedUrls.some((u) => u.includes("/api/memory/facts"))).toBe(false);
    expect(requestedUrls.some((u) => /\/api\/memory(\?|$)/.test(u))).toBe(false);

    // Changing boardName triggers exactly one new /api/memory/stats call and preserves
    // badge rendering when facts === 0 && total > 0.
    rerender(
      <ProjectHub projectName="barkcli" projectRoot="/Users/me/barkcli" boardName="sprint2" hideHeader />
    );

    await waitFor(() => {
      expect(screen.getByText("0 facts")).toBeInTheDocument();
    });

    const afterRerender = requestedUrls.filter((u) => u.includes("/api/memory"));
    expect(afterRerender).toEqual([
      "/api/memory/stats?name=dev",
      "/api/memory/stats?name=sprint2",
    ]);
  });
});
