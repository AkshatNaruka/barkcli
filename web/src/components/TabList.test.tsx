import React, { useState } from "react";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Tab, TabList } from "./TabList";

function DemoTabs() {
  const [active, setActive] = useState("one");
  return (
    <div>
      <span id="tabs-heading">Sections</span>
      <TabList labelledBy="tabs-heading">
        <Tab selected={active === "one"} controls="panel-one" onClick={() => setActive("one")}>
          One
        </Tab>
        <Tab selected={active === "two"} controls="panel-two" onClick={() => setActive("two")}>
          Two
        </Tab>
        <Tab selected={active === "three"} controls="panel-three" onClick={() => setActive("three")}>
          Three
        </Tab>
      </TabList>
      <div id={`panel-${active}`} role="tabpanel">
        Panel {active}
      </div>
    </div>
  );
}

describe("TabList and Tab", () => {
  it("exposes valid ARIA roles, aria-labelledby, aria-selected, aria-controls, and roving tabIndex", async () => {
    const user = userEvent.setup();
    render(<DemoTabs />);

    const tablist = screen.getByRole("tablist", { name: "Sections" });
    expect(tablist).toHaveAttribute("aria-labelledby", "tabs-heading");

    const one = screen.getByRole("tab", { name: "One" });
    const two = screen.getByRole("tab", { name: "Two" });
    const three = screen.getByRole("tab", { name: "Three" });

    expect(one).toHaveAttribute("aria-selected", "true");
    expect(one).toHaveAttribute("aria-controls", "panel-one");
    expect(one).toHaveAttribute("tabindex", "0");
    expect(two).toHaveAttribute("aria-selected", "false");
    expect(two).toHaveAttribute("tabindex", "-1");
    expect(three).toHaveAttribute("tabindex", "-1");

    one.focus();
    await user.keyboard("{ArrowRight}");
    expect(two).toHaveFocus();

    await user.keyboard("{End}");
    expect(three).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(three).toHaveAttribute("aria-selected", "true");
    expect(three).toHaveAttribute("tabindex", "0");
    expect(one).toHaveAttribute("tabindex", "-1");
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Panel three");

    await user.keyboard("{Home}");
    expect(one).toHaveFocus();
  });
});
