import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QuickOpen } from "./QuickOpen";

const api = vi.hoisted(() => ({
  fetchRepoTree: vi.fn(),
  fetchRepoFile: vi.fn(),
  openInEditor: vi.fn(),
}));
vi.mock("../lib/api", () => api);

describe("QuickOpen", () => {
  it("searches the real tree, previews a file, and asks Bark", async () => {
    api.fetchRepoTree.mockResolvedValue({
      root: "/tmp/project",
      entries: [
        { path: "src/App.tsx", name: "App.tsx", kind: "file" },
        { path: "src/auth.ts", name: "auth.ts", kind: "file" },
      ],
    });
    api.fetchRepoFile.mockResolvedValue({
      path: "src/auth.ts",
      content: "export function requireAuth() {}\n",
      bytes: 36,
      truncated: false,
      binary: false,
    });
    const onAskBark = vi.fn();
    const user = userEvent.setup();

    render(<QuickOpen open onClose={vi.fn()} onAskBark={onAskBark} />);

    await waitFor(() => expect(screen.getByText("src/auth.ts")).toBeTruthy());
    await user.click(screen.getByText("src/auth.ts"));
    await waitFor(() => expect(screen.getByTestId("quick-open-code").textContent).toContain("export function requireAuth"));
    await user.click(screen.getByRole("button", { name: "Ask Bark" }));
    expect(onAskBark).toHaveBeenCalledWith("src/auth.ts");
  });

  it("preview is syntax highlighted", async () => {
    api.fetchRepoTree.mockResolvedValue({ root: "/tmp/p", entries: [{ path: "src/auth.ts", name: "auth.ts", kind: "file" }] });
    api.fetchRepoFile.mockResolvedValue({
      path: "src/auth.ts",
      content: "// guard\nexport const limit = 3;\nconst s = \"```\";\n",
      bytes: 50,
      truncated: false,
      binary: false,
    });
    render(<QuickOpen open onClose={vi.fn()} />);
    await waitFor(() => expect(document.querySelector(".hljs-keyword")).not.toBeNull());
    const code = screen.getByTestId("quick-open-code");
    expect(code.querySelector(".hljs-comment")?.textContent).toBe("// guard");
    // Backticks inside the file do not break the preview.
    expect(code.textContent).toContain('const s = "```";');
    // Line numbers stay alongside.
    expect(screen.getByTestId("quick-open-gutter").textContent).toContain("3");
  });
});
