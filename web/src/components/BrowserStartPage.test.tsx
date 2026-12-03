import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";

vi.mock("../lib/api", () => ({
  fetchDevServers: vi.fn(async () => [{ port: 5173, url: "http://localhost:5173" }]),
}));

import { BrowserStartPage } from "./BrowserStartPage";

describe("BrowserStartPage", () => {
  it("lists detected dev servers first and opens them", async () => {
    const onOpen = vi.fn();
    render(<BrowserStartPage onOpen={onOpen} />);
    const running = await screen.findByRole("button", { name: /localhost:5173.*running/i });
    await userEvent.setup().click(running);
    expect(onOpen).toHaveBeenCalledWith("http://localhost:5173");
    // Presets that are not running are still offered, without the running label.
    expect(screen.getByRole("button", { name: /^localhost:8080$/ })).toBeInTheDocument();
  });

  it("does not promise automatic detection it does not do", () => {
    render(<BrowserStartPage onOpen={() => {}} />);
    expect(screen.queryByText(/automatically/i)).toBeNull();
  });
});
