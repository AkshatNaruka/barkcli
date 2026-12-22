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
    const toggles = screen.getAllByRole("switch", { name: /Disable for agents/i });
    expect(titleBtn.contains(toggles[0])).toBe(false);
    expect(toggles[0].contains(titleBtn)).toBe(false);
    expect(titleBtn.closest('[role="button"]')).toBeNull();
  });

  it("renders accessible switch toggles with >=24px hit area and toggles without opening the detail sheet", async () => {
    const user = userEvent.setup();
    const fetchSpy = vi.mocked(window.fetch);
    render(<SkillsView />);

    const switches = await screen.findAllByRole("switch", { name: /Disable for agents/i });
    expect(switches).toHaveLength(2);

    for (const sw of switches) {
      expect(sw).toHaveAttribute("aria-checked", "true");
      expect(sw).not.toHaveAttribute("aria-pressed");
      expect(sw).toHaveClass("min-w-[36px]", "min-h-[24px]", "h-7");
    }

    await user.click(switches[0]);

    await waitFor(() => {
      expect(switches[0]).toHaveAttribute("aria-checked", "false");
    });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(fetchSpy).toHaveBeenCalledWith(
      "/api/skills/mvp",
      expect.objectContaining({
        method: "PATCH",
        body: JSON.stringify({ enabled: false }),
      }),
    );
  });

  it("stops click and Enter/Space keydown propagation on skill toggle switches", async () => {
    const user = userEvent.setup();
    const ancestorClick = vi.fn();
    const ancestorKeyDown = vi.fn();

    render(
      <div onClick={ancestorClick} onKeyDown={ancestorKeyDown}>
        <SkillsView />
      </div>,
    );

    const switches = await screen.findAllByRole("switch", { name: /Disable for agents/i });
    const firstSwitch = switches[0];

    await user.click(firstSwitch);
    expect(ancestorClick).not.toHaveBeenCalled();
    expect(firstSwitch).toHaveAttribute("aria-checked", "false");

    firstSwitch.focus();
    await user.keyboard("{Enter}");
    expect(ancestorKeyDown).not.toHaveBeenCalled();
    expect(firstSwitch).toHaveAttribute("aria-checked", "true");

    await user.keyboard(" ");
    expect(ancestorKeyDown).not.toHaveBeenCalled();
    expect(firstSwitch).toHaveAttribute("aria-checked", "false");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("keeps gap-2.5 between Toggle switch and close button in the detail sheet header", async () => {
    const user = userEvent.setup();
    render(<SkillsView />);

    const mvpButton = await screen.findByRole("button", { name: "MVP Slicer" });
    await user.click(mvpButton);

    await screen.findByText(/MVP Slicer instructions/i);
    const dialog = screen.getByRole("dialog", { name: "MVP Slicer" });
    const headerRow = dialog.querySelector("header > div");
    expect(headerRow).toHaveClass("gap-2.5");

    const sheetSwitch = dialog.querySelector('[role="switch"]');
    expect(sheetSwitch).not.toBeNull();
    expect(sheetSwitch).toHaveAttribute("aria-checked", "true");
    expect(sheetSwitch).toHaveClass("min-w-[36px]", "min-h-[24px]", "h-7");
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
});
