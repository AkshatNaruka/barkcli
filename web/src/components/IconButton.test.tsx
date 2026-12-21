import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { IconButton } from "./IconButton";
import { Icon } from "./Icon";

describe("IconButton", () => {
  it("renders a button with aria-label and default title equal to label", async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    render(
      <IconButton label="Close panel" onClick={onClick}>
        <Icon name="x" size={14} />
      </IconButton>
    );

    const btn = screen.getByRole("button", { name: "Close panel" });
    expect(btn).toHaveAttribute("type", "button");
    expect(btn).toHaveAttribute("title", "Close panel");

    await user.click(btn);
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("uses custom tooltip for title while preserving aria-label", () => {
    render(
      <IconButton label="Delete card Build pipeline" tooltip="Delete card">
        <Icon name="trash" size={14} />
      </IconButton>
    );

    const btn = screen.getByRole("button", { name: "Delete card Build pipeline" });
    expect(btn).toHaveAttribute("title", "Delete card");
  });

  it("forwards refs and allows overriding button type", () => {
    const ref = createRef<HTMLButtonElement>();
    render(
      <IconButton ref={ref} label="Submit form" type="submit">
        <Icon name="check" size={14} />
      </IconButton>
    );

    const btn = screen.getByRole("button", { name: "Submit form" });
    expect(btn).toHaveAttribute("type", "submit");
    expect(ref.current).toBe(btn);
  });
});

// Compile-time contract check: omitting label must fail tsc.
// eslint-disable-next-line @typescript-eslint/no-unused-vars
function _compileTimeIconButtonCheck() {
  return (
    // @ts-expect-error IconButton requires a non-optional label prop
    <IconButton>
      <Icon name="x" size={14} />
    </IconButton>
  );
}
