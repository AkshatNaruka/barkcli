import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SkillsView } from "./SkillsView";

const mockSkills = [
  {
    id: "mvp",
    name: "MVP Slicer",
    description: "Ship smallest useful increment",
    triggers: ["mvp", "intake"],
    source: "builtin",
    enabled: true,
  },
  {
    id: "tdd",
    name: "Test Driven Development",
    description: "Red Green Refactor lifecycle",
    triggers: ["tdd", "test"],
    source: "builtin",
    enabled: true,
  },
];

describe("SkillsView", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.spyOn(window, "fetch").mockImplementation(async (url: any) => {
      const urlStr = String(url);
      if (urlStr.includes("/api/skills/mvp")) {
        return {
          ok: true,
          json: async () => ({
            id: "mvp",
            name: "MVP Slicer",
            description: "Ship smallest useful increment",
            content: "# MVP Slicer instructions",
            triggers: ["mvp", "intake"],
            source: "builtin",
            enabled: true,
          }),
        } as any;
      }
      if (urlStr.includes("/api/skills")) {
        return {
          ok: true,
          json: async () => ({ skills: mockSkills }),
        } as any;
      }
      return { ok: true, json: async () => ({}) } as any;
    });
  });

  it("renders skills list and enables viewing skill details", async () => {
    render(<SkillsView />);

    await waitFor(() => {
      expect(screen.getByText("MVP Slicer")).toBeInTheDocument();
      expect(screen.getByText("Test Driven Development")).toBeInTheDocument();
    });

    const mvpCard = screen.getByText("MVP Slicer");
    await userEvent.click(mvpCard);

    await waitFor(() => {
      expect(screen.getByText(/MVP Slicer instructions/i)).toBeInTheDocument();
    });
  });

  it("renders installed skill cards with flat sibling title and toggle buttons", async () => {
    render(<SkillsView />);

    const titleBtn = await screen.findByRole("button", { name: "MVP Slicer" });
    const toggles = screen.getAllByRole("button", { name: /Disable for agents/i });
    expect(titleBtn.contains(toggles[0])).toBe(false);
    expect(toggles[0].contains(titleBtn)).toBe(false);
    expect(titleBtn.closest('[role="button"]')).toBeNull();
  });

  it("opens skill detail drawer and create modal inside AccessibleDialog with Escape dismissal", async () => {
    const user = userEvent.setup();
    const { container } = render(<SkillsView />);

    const mvpButton = await screen.findByRole("button", { name: "MVP Slicer" });
    await user.click(mvpButton);

    const drawer = await screen.findByRole("dialog", { name: "MVP Slicer" });
    expect(drawer).toHaveAttribute("aria-modal", "true");
    expect(drawer.parentElement).toHaveClass("bark-dialog-scrim-drawer");
    expect(container).toHaveAttribute("inert");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "MVP Slicer" })).not.toBeInTheDocument();
    expect(container).not.toHaveAttribute("inert");
    expect(mvpButton).toHaveFocus();

    const newSkillBtn = screen.getByRole("button", { name: /New skill/i });
    await user.click(newSkillBtn);

    const modal = screen.getByRole("dialog", { name: "New skill" });
    expect(modal).toHaveAttribute("aria-modal", "true");
    expect(modal).toHaveAttribute("aria-labelledby");
    expect(modal.parentElement).toHaveClass("bark-dialog-scrim-top");
    expect(container).toHaveAttribute("inert");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "New skill" })).not.toBeInTheDocument();
    expect(newSkillBtn).toHaveFocus();
  });

  it("renders disabled skill cards without opacity-60 using recessed surface and dashed border", async () => {
    vi.spyOn(window, "fetch").mockImplementation(async (url: any) => {
      if (String(url).includes("/api/skills")) {
        return {
          ok: true,
          json: async () => ({
            skills: [
              {
                id: "dev",
                name: "developer",
                description: "Feature developer: spec -> slices -> build loop",
                triggers: ["build", "implement"],
                source: "project",
                enabled: false,
              },
            ],
          }),
        } as any;
      }
      return { ok: true, json: async () => ({}) } as any;
    });

    render(<SkillsView />);

    const titleBtn = await screen.findByRole("button", { name: "developer" });
    const card = titleBtn.closest("div.rounded-lg");
    expect(card).not.toBeNull();
    expect(card).toHaveClass("bg-surface", "border-dashed");
    expect(card).not.toHaveClass("opacity-60");
  });
});
