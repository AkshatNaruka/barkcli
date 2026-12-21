import { describe, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { PullRequestDetailView } from "./PullRequestDetailView";

const fetchPullRequestDetail = vi.fn();

vi.mock("../lib/api", () => ({
  fetchPullRequestDetail: (prNumber: number) => fetchPullRequestDetail(prNumber),
}));

describe("PullRequestDetailView keyboard accessibility", () => {
  it("exposes changed-file rows as native buttons that filter the diff via Enter and Space", async () => {
    fetchPullRequestDetail.mockResolvedValue({
      number: 42,
      title: "Improve keyboard access",
      body: "Adds native button semantics.",
      head_ref: "feat/a11y",
      base_ref: "master",
      state: "OPEN",
      is_draft: false,
      url: "https://github.com/AkshatNaruka/barkcli/pull/42",
      updated_at: "2026-12-17T00:00:00Z",
      created_at: "2026-12-17T00:00:00Z",
      author: "dev",
      additions: 12,
      deletions: 4,
      changed_files: 1,
      files: [
        {
          path: "web/src/components/InteractiveRow.tsx",
          additions: 12,
          deletions: 4,
          change_type: "M",
        },
      ],
      diff: "diff --git a/web/src/components/InteractiveRow.tsx b/web/src/components/InteractiveRow.tsx\n+export function InteractiveRow() {}",
      commits: [],
      comments: [],
    });

    const user = userEvent.setup();
    render(<PullRequestDetailView prNumber={42} onClose={vi.fn()} />);

    const fileRow = await screen.findByRole("button", {
      name: /web\/src\/components\/InteractiveRow\.tsx/i,
    });
    expect(fileRow.tagName).toBe("BUTTON");
    expect(fileRow).toHaveAttribute("type", "button");

    fileRow.focus();
    await user.keyboard("{Enter}");

    const filterBanner = await screen.findByText(/Filtered to file:/i);
    expect(filterBanner).toHaveTextContent("web/src/components/InteractiveRow.tsx");

    // Return to Summary tab and activate with Space.
    await user.click(screen.getByRole("tab", { name: /Summary/i }));
    const fileRowAgain = await screen.findByRole("button", {
      name: /web\/src\/components\/InteractiveRow\.tsx/i,
    });
    fileRowAgain.focus();
    await user.keyboard(" ");
    expect(await screen.findByText(/Filtered to file:/i)).toBeInTheDocument();
  });
});
