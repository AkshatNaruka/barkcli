import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { InteractiveRow } from "./InteractiveRow";

describe("InteractiveRow", () => {
  it("renders a full-width left-aligned native button and activates on Enter and Space", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();

    render(
      <InteractiveRow onClick={onClick} aria-expanded={false} className="px-2 py-1">
        <span>Inspect file</span>
      </InteractiveRow>
    );

    const button = screen.getByRole("button", { name: "Inspect file" });
    expect(button.tagName).toBe("BUTTON");
    expect(button).toHaveAttribute("type", "button");
    expect(button).toHaveAttribute("aria-expanded", "false");
    expect(button).toHaveClass("w-full", "text-left");

    await user.tab();
    expect(button).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(onClick).toHaveBeenCalledTimes(1);

    await user.keyboard(" ");
    expect(onClick).toHaveBeenCalledTimes(2);
  });

  it("renders a non-interactive div without tab stop or aria-expanded when interactive={false}", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();

    render(
      <InteractiveRow interactive={false} onClick={onClick} aria-expanded={true} data-testid="static-row">
        <span>Scratch workspace</span>
      </InteractiveRow>
    );

    expect(screen.queryByRole("button")).toBeNull();
    const row = screen.getByTestId("static-row");
    expect(row.tagName).toBe("DIV");
    expect(row).not.toHaveAttribute("aria-expanded");
    expect(row).not.toHaveAttribute("tabindex");

    await user.click(row);
    expect(onClick).not.toHaveBeenCalled();
  });
});
