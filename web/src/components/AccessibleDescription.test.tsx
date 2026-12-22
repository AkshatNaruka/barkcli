import React from "react";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { AccessibleDescription, useAccessibleDescription } from "./AccessibleDescription";

function DemoControl({ label, description }: { label: string; description?: string | null }) {
  const desc = useAccessibleDescription(description);
  return (
    <>
      <button type="button" {...desc.describedByProps}>
        {label}
      </button>
      {desc.description}
    </>
  );
}

describe("AccessibleDescription", () => {
  it("renders a visually hidden description element linked via aria-describedby", () => {
    render(<DemoControl label="Docs" description="Documentation and guides" />);

    const button = screen.getByRole("button", { name: "Docs" });
    expect(button).toHaveAccessibleName("Docs");
    expect(button).toHaveAccessibleDescription("Documentation and guides");

    const descId = button.getAttribute("aria-describedby");
    expect(descId).toBeTruthy();
    const descEl = document.getElementById(descId!);
    expect(descEl).toHaveClass("sr-only");
    expect(button).not.toContainElement(descEl);
  });

  it("omits aria-describedby and renders nothing when description is empty", () => {
    render(<DemoControl label="Settings" description="   " />);

    const button = screen.getByRole("button", { name: "Settings" });
    expect(button).not.toHaveAttribute("aria-describedby");
    expect(document.querySelector(".sr-only")).toBeNull();
  });

  it("renders null from AccessibleDescription when children are empty", () => {
    const { container } = render(<AccessibleDescription id="empty-desc">{""}</AccessibleDescription>);
    expect(container.firstChild).toBeNull();
  });
});
