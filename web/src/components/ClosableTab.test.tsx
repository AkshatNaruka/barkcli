import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ClosableTab } from "./ClosableTab";

function TablistHarness({ onClose = vi.fn() }: { onClose?: (id: string) => void }) {
  const [active, setActive] = useState("t1");
  const tabs = [
    { id: "t1", label: "Terminal 1" },
    { id: "t2", label: "Terminal 2" },
    { id: "t3", label: "Terminal 3" },
  ];

  return (
    <div role="tablist" aria-label="Terminal tabs">
      {tabs.map((tab) => (
        <ClosableTab
          key={tab.id}
          label={tab.label}
          selected={active === tab.id}
          onSelect={() => setActive(tab.id)}
          onClose={() => onClose(tab.id)}
        />
      ))}
    </div>
  );
}

describe("ClosableTab", () => {
  it("renders sibling tab and close buttons with roving tabindex and arrow/Home/End navigation", async () => {
    const user = userEvent.setup();
    const onClose = vi.fn();
    render(<TablistHarness onClose={onClose} />);

    const tab1 = screen.getByRole("tab", { name: "Terminal 1" });
    const tab2 = screen.getByRole("tab", { name: "Terminal 2" });
    const tab3 = screen.getByRole("tab", { name: "Terminal 3" });
    const close1 = screen.getByRole("button", { name: "Close Terminal 1" });

    // Close button is a sibling, never nested inside the tab button.
    expect(tab1).not.toContainElement(close1);
    expect(tab1).toHaveAttribute("aria-selected", "true");
    expect(tab1).toHaveAttribute("tabindex", "0");
    expect(tab2).toHaveAttribute("aria-selected", "false");
    expect(tab2).toHaveAttribute("tabindex", "-1");

    await user.tab();
    expect(tab1).toHaveFocus();

    await user.keyboard("{ArrowRight}");
    expect(tab2).toHaveFocus();
    expect(tab2).toHaveAttribute("aria-selected", "true");
    expect(tab1).toHaveAttribute("tabindex", "-1");

    await user.keyboard("{End}");
    expect(tab3).toHaveFocus();
    expect(tab3).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Home}");
    expect(tab1).toHaveFocus();
    expect(tab1).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{ArrowLeft}");
    expect(tab3).toHaveFocus();
    expect(tab3).toHaveAttribute("aria-selected", "true");

    // Tab moves to the sibling close button and Enter activates it.
    await user.tab();
    const close3 = screen.getByRole("button", { name: "Close Terminal 3" });
    expect(close3).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalledWith("t3");
  });
});
