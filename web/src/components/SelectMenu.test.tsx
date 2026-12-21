import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SelectMenu } from "./SelectMenu";
import { QuietSelect } from "./QuietSelect";

describe("SelectMenu", () => {
  it("opens, selects, and returns focus", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <SelectMenu
        ariaLabel="Board"
        value="dev"
        onChange={onChange}
        options={[
          { value: "dev", label: "dev.board" },
          { value: "phase4", label: "phase4.board" },
        ]}
      />
    );

    const trigger = screen.getByRole("combobox", { name: "Board" });
    await user.click(trigger);
    expect(screen.getByRole("listbox", { name: "Board" })).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: "phase4.board" }));

    expect(onChange).toHaveBeenCalledWith("phase4");
    await waitFor(() => expect(trigger).toHaveFocus());
  });

  it("closes on Escape and outside click", async () => {
    const user = userEvent.setup();
    render(
      <SelectMenu
        ariaLabel="Priority"
        value="low"
        onChange={vi.fn()}
        options={[{ value: "low", label: "Low" }]}
      />
    );
    const trigger = screen.getByRole("combobox", { name: "Priority" });
    await user.click(trigger);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();

    await user.click(trigger);
    await user.click(document.body);
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("supports arrow-key navigation", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <SelectMenu
        ariaLabel="Role"
        value="builder"
        onChange={onChange}
        options={[
          { value: "builder", label: "Builder" },
          { value: "reviewer", label: "Reviewer" },
        ]}
      />
    );
    await user.click(screen.getByRole("combobox", { name: "Role" }));
    await user.keyboard("{ArrowDown}{Enter}");
    expect(onChange).toHaveBeenCalledWith("reviewer");
  });

  it("rises from the composer's top edge instead of floating mid-thread", async () => {
    const user = userEvent.setup();
    const { container } = render(
      <div className="thread-composer">
        <SelectMenu
          ariaLabel="Composer mode"
          value="ask"
          onChange={vi.fn()}
          options={[{ value: "ask", label: "Ask" }]}
        />
      </div>
    );
    const composer = container.querySelector(".thread-composer") as HTMLElement;
    const trigger = screen.getByRole("combobox", { name: "Composer mode" });
    const rect = (top: number, bottom: number, left: number, width: number) =>
      ({ top, bottom, left, right: left + width, width, height: bottom - top, x: left, y: top, toJSON: () => ({}) }) as DOMRect;
    // Composer card sits near the bottom of the window; the trigger is its
    // bottom row, where a menu anchored to the button alone would cover text.
    composer.getBoundingClientRect = () => rect(500, 700, 100, 800);
    trigger.getBoundingClientRect = () => rect(650, 690, 120, 100);

    await user.click(trigger);

    const listbox = screen.getByRole("listbox", { name: "Composer mode" });
    // 500 (composer top) − 320 (menu cap) − 8 (gap). Hanging off the trigger
    // would have been 650 − 320 − 8 = 322.
    expect(parseFloat(listbox.style.top)).toBe(172);
    expect(parseFloat(listbox.style.maxHeight)).toBe(320);
  });
  it("forwards aria-label and aria-labelledby to both combobox trigger and listbox popover", async () => {
    const user = userEvent.setup();
    render(
      <div>
        <span id="status-heading">Card status</span>
        <SelectMenu
          aria-labelledby="status-heading"
          value="todo"
          onChange={vi.fn()}
          options={[
            { value: "todo", label: "To Do" },
            { value: "done", label: "Done" },
          ]}
        />
      </div>
    );

    const trigger = screen.getByRole("combobox", { name: "Card status" });
    expect(trigger).toHaveAttribute("aria-labelledby", "status-heading");

    await user.click(trigger);
    const listbox = screen.getByRole("listbox", { name: "Card status" });
    expect(listbox).toHaveAttribute("aria-labelledby", "status-heading");
  });

  it("supports kebab-case aria-label on SelectMenu", async () => {
    const user = userEvent.setup();
    render(
      <SelectMenu
        aria-label="Workspace filter"
        value="all"
        onChange={vi.fn()}
        options={[{ value: "all", label: "All" }]}
      />
    );

    const trigger = screen.getByRole("combobox", { name: "Workspace filter" });
    expect(trigger).toHaveAttribute("aria-label", "Workspace filter");
    await user.click(trigger);
    expect(screen.getByRole("listbox", { name: "Workspace filter" })).toHaveAttribute(
      "aria-label",
      "Workspace filter"
    );
  });
});

describe("QuietSelect", () => {
  it("adapts native option children to the shared menu", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <QuietSelect value="a" onChange={onChange} aria-label="Choice">
        <option value="a">Alpha</option>
        <option value="b">Beta</option>
      </QuietSelect>
    );

    await user.click(screen.getByRole("combobox", { name: "Choice" }));
    expect(screen.getByRole("listbox", { name: "Choice" })).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: "Beta" }));
    expect(onChange).toHaveBeenCalledWith(expect.objectContaining({ target: { value: "b" } }));
  });

  it("supports aria-labelledby and forwards it to both trigger and listbox", async () => {
    const user = userEvent.setup();
    render(
      <div>
        <label id="env-label">Environment</label>
        <QuietSelect value="prod" onChange={vi.fn()} aria-labelledby="env-label">
          <option value="dev">Development</option>
          <option value="prod">Production</option>
        </QuietSelect>
      </div>
    );

    const trigger = screen.getByRole("combobox", { name: "Environment" });
    expect(trigger).toHaveAttribute("aria-labelledby", "env-label");
    await user.click(trigger);
    expect(screen.getByRole("listbox", { name: "Environment" })).toHaveAttribute(
      "aria-labelledby",
      "env-label"
    );
  });
});

// Compile-time contract checks: omitting an accessible label must fail tsc.
// eslint-disable-next-line @typescript-eslint/no-unused-vars
function _compileTimeLabelChecks() {
  return (
    <>
      {/* @ts-expect-error SelectMenu requires ariaLabel/aria-label or ariaLabelledBy/aria-labelledby */}
      <SelectMenu value="a" onChange={() => {}} options={[{ value: "a", label: "A" }]} />
      {/* @ts-expect-error QuietSelect requires aria-label or aria-labelledby */}
      <QuietSelect value="a" onChange={() => {}}>
        <option value="a">A</option>
      </QuietSelect>
    </>
  );
}
