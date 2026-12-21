import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { FormField } from "./FormField";
import { QuietSelect } from "./QuietSelect";

describe("FormField", () => {
  it("associates its label with a direct native input via generated htmlFor/id", () => {
    render(
      <FormField label="Project name">
        <input type="text" placeholder="barkcli" />
      </FormField>
    );

    const input = screen.getByLabelText("Project name");
    expect(input.tagName).toBe("INPUT");
    expect(input).toHaveAttribute("id");
    expect(input.getAttribute("id")).toBeTruthy();
  });

  it("associates its label with native textarea and select controls", () => {
    render(
      <div>
        <FormField label="Description">
          <textarea />
        </FormField>
        <FormField label="Priority" id="custom-priority">
          <select defaultValue="medium">
            <option value="low">Low</option>
            <option value="medium">Medium</option>
          </select>
        </FormField>
      </div>
    );

    expect(screen.getByLabelText("Description").tagName).toBe("TEXTAREA");
    const select = screen.getByLabelText("Priority");
    expect(select.tagName).toBe("SELECT");
    expect(select).toHaveAttribute("id", "custom-priority");
  });

  it("binds aria-labelledby to QuietSelect via render-prop children", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <FormField label="Target column" hint="Where new items start">
        {({ "aria-labelledby": ariaLabelledBy }) => (
          <QuietSelect
            aria-labelledby={ariaLabelledBy}
            value="todo"
            onChange={(e) => onChange(e.target.value)}
          >
            <option value="todo">To Do</option>
            <option value="doing">Doing</option>
          </QuietSelect>
        )}
      </FormField>
    );

    expect(screen.getByText("Where new items start")).toBeInTheDocument();
    const combobox = screen.getByRole("combobox", { name: "Target column" });
    await user.click(combobox);
    expect(screen.getByRole("listbox", { name: "Target column" })).toBeInTheDocument();
    await user.click(screen.getByRole("option", { name: "Doing" }));
    expect(onChange).toHaveBeenCalledWith("doing");
  });
});
