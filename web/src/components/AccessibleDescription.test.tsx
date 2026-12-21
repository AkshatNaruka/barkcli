import React from "react";
import { describe, expect, it } from "vitest";
import { render, screen } from "@testing-library/react";
import { AccessibleDescription, useAccessibleDescription } from "./AccessibleDescription";

function TestControl({ label, description }: { label: string; description?: string | null }) {
  const desc = useAccessibleDescription(description);
  return (
    <div>
      <button type="button" aria-describedby={desc.describedBy}>
        {label}
      </button>
      {desc.description}
    </div>
  );
}

describe("AccessibleDescription", () => {
  it("attaches sr-only supplementary context via aria-describedby without changing accessible name", () => {
    render(<TestControl label="Docs" description="Documentation and guides" />);

    const button = screen.getByRole("button", { name: "Docs" });
    expect(button).toHaveAccessibleName("Docs");
    expect(button).toHaveAccessibleDescription("Documentation and guides");
    const descId = button.getAttribute("aria-describedby");
    expect(descId).toBeTruthy();
    const descNode = document.getElementById(descId!);
    expect(descNode).toHaveClass("sr-only");
    expect(descNode).toHaveTextContent("Documentation and guides");
  });

  it("omits aria-describedby and description node when text is empty", () => {
    render(<TestControl label="Settings" description="   " />);

    const button = screen.getByRole("button", { name: "Settings" });
    expect(button).not.toHaveAttribute("aria-describedby");
  });

  it("renders a standalone AccessibleDescription span with sr-only class", () => {
    render(<AccessibleDescription id="custom-desc">3 items</AccessibleDescription>);
    const node = document.getElementById("custom-desc");
    expect(node).toHaveClass("sr-only");
    expect(node).toHaveTextContent("3 items");
  });
});
