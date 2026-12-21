import React from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRovingTabIndex, type RovingOrientation } from "./useRovingTabIndex";

function RovingFixture({
  orientation = "horizontal",
  loop = true,
  onMove,
}: {
  orientation?: RovingOrientation;
  loop?: boolean;
  onMove?: (el: HTMLElement, idx: number) => void;
}) {
  const { onKeyDown } = useRovingTabIndex<HTMLDivElement>({
    orientation,
    loop,
    selector: '[role="tab"]',
    onMove,
  });

  return (
    <div role="tablist" onKeyDown={onKeyDown}>
      <button type="button" role="tab" tabIndex={0}>First</button>
      <button type="button" role="tab" tabIndex={-1} disabled>Disabled</button>
      <button type="button" role="tab" tabIndex={-1}>Second</button>
      <button type="button" role="tab" tabIndex={-1} aria-disabled="true">AriaDisabled</button>
      <button type="button" role="tab" tabIndex={-1}>Third</button>
    </div>
  );
}

describe("useRovingTabIndex", () => {
  it("supports horizontal ArrowRight, ArrowLeft, Home, End, wrapping, and skipping disabled items", async () => {
    const user = userEvent.setup();
    const onMove = vi.fn();
    render(<RovingFixture orientation="horizontal" onMove={onMove} />);

    const first = screen.getByRole("tab", { name: "First" });
    const second = screen.getByRole("tab", { name: "Second" });
    const third = screen.getByRole("tab", { name: "Third" });

    first.focus();
    await user.keyboard("{ArrowRight}");
    expect(second).toHaveFocus();

    await user.keyboard("{ArrowRight}");
    expect(third).toHaveFocus();

    // Wraps from last to first
    await user.keyboard("{ArrowRight}");
    expect(first).toHaveFocus();

    // Wraps from first to last
    await user.keyboard("{ArrowLeft}");
    expect(third).toHaveFocus();

    await user.keyboard("{Home}");
    expect(first).toHaveFocus();

    await user.keyboard("{End}");
    expect(third).toHaveFocus();
    expect(onMove).toHaveBeenCalledTimes(6);
  });

  it("supports vertical ArrowDown and ArrowUp navigation without wrapping when loop is false", async () => {
    const user = userEvent.setup();
    render(<RovingFixture orientation="vertical" loop={false} />);

    const first = screen.getByRole("tab", { name: "First" });
    const second = screen.getByRole("tab", { name: "Second" });
    const third = screen.getByRole("tab", { name: "Third" });

    first.focus();
    await user.keyboard("{ArrowUp}");
    expect(first).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(second).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(third).toHaveFocus();

    await user.keyboard("{ArrowDown}");
    expect(third).toHaveFocus();
  });
});
