import { afterEach, describe, expect, it, vi } from "vitest";

describe("VS Code async YAML loading", () => {
  afterEach(() => {
    delete (window as any).acquireVsCodeApi;
    vi.resetModules();
  });

  it("awaits async js-yaml parsing on initial VS Code load without dropping board state", async () => {
    const postMessage = vi.fn();
    (window as any).acquireVsCodeApi = () => ({ postMessage });

    const { fetchBoard } = await import("./api");

    // Extension posts initial 'load' before or while fetchBoard() runs.
    window.dispatchEvent(
      new MessageEvent("message", {
        data: {
          type: "load",
          yaml: "title: sprint-board\ncolumns:\n  - id: todo\n    name: Todo\ncards:\n  - id: c-1\n    title: Async YAML card\n    column: todo\n",
        },
      })
    );

    const board = await fetchBoard();
    expect(board).not.toBeNull();
    expect(board?.title).toBe("sprint-board");
    expect(board?.cards).toHaveLength(1);
    expect(board?.cards[0].id).toBe("c-1");
    expect(board?.cards[0].title).toBe("Async YAML card");
    expect(board?.cards[0].labels).toEqual([]);
  });

  it("applies subsequent VS Code load messages in order", async () => {
    const postMessage = vi.fn();
    (window as any).acquireVsCodeApi = () => ({ postMessage });

    const { fetchBoard } = await import("./api");

    window.dispatchEvent(
      new MessageEvent("message", {
        data: {
          type: "load",
          yaml: "title: board-v1\ncolumns: []\ncards: []\n",
        },
      })
    );
    window.dispatchEvent(
      new MessageEvent("message", {
        data: {
          type: "load",
          yaml: "title: board-v2\ncolumns: []\ncards: []\n",
        },
      })
    );

    const board = await fetchBoard();
    expect(board?.title).toBe("board-v2");
  });
});
