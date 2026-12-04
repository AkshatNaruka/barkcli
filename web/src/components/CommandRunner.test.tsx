import { describe, expect, it, vi } from "vitest";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { CommandRunner } from "./CommandRunner";

const api = vi.hoisted(() => ({
  fetchProject: vi.fn(),
  runProjectCommand: vi.fn(),
  streamProjectCommand: vi.fn(async (_cmd: string, _onEvent: (e: any) => void, _t?: number, _s?: AbortSignal) => false),
  openInEditor: vi.fn(async () => ({ opened: true })),
}));
vi.mock("../lib/api", () => api);
vi.mock("../lib/desktop", () => ({
  isDesktop: () => false,
  openTerminal: vi.fn(async () => false),
}));

describe("CommandRunner", () => {
  it("runs a discovered project command and shows its output", async () => {
    api.fetchProject.mockResolvedValue({
      root: "/tmp/project",
      commands: [{ id: "pwd", label: "Show project root", command: "pwd" }],
    });
    api.runProjectCommand.mockResolvedValue({
      ok: true,
      command: "pwd",
      exit_code: 0,
      stdout: "/tmp/project\n",
      stderr: "",
      duration_ms: 4,
      timed_out: false,
      cwd: "/tmp/project",
    });
    const user = userEvent.setup();

    render(<CommandRunner open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Show project root")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /Run/ }));

    await waitFor(() => expect(api.runProjectCommand).toHaveBeenCalledWith("pwd"));
    expect((await screen.findAllByText("/tmp/project")).length).toBeGreaterThan(0);
  });

  it("streams output", async () => {
    api.fetchProject.mockResolvedValue({ root: "/tmp/project", commands: [{ id: "t", label: "Test", command: "npm test" }] });
    let finish: () => void = () => {};
    api.streamProjectCommand.mockImplementation(async (_cmd: string, onEvent: (e: any) => void) => {
      onEvent({ type: "line", stream: "stdout", text: "building…" });
      await new Promise<void>((resolve) => (finish = resolve));
      onEvent({ type: "line", stream: "stdout", text: "done" });
      onEvent({ type: "exit", exit_code: 0, ok: true, timed_out: false, duration_ms: 12 });
      return true;
    });
    const user = userEvent.setup();
    render(<CommandRunner open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Test")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /Run/ }));
    // The first line shows while the command is still running.
    expect(await screen.findByText("building…")).toBeInTheDocument();
    expect(screen.getByText("running…")).toBeInTheDocument();
    finish();
    expect(await screen.findByText("done")).toBeInTheDocument();
    expect(await screen.findByText("exit 0")).toBeInTheDocument();
    expect(api.runProjectCommand).not.toHaveBeenCalledWith("npm test");
  });

  it("failure paths are links", async () => {
    api.fetchProject.mockResolvedValue({ root: "/tmp/project", commands: [{ id: "t", label: "Test", command: "cargo test" }] });
    api.streamProjectCommand.mockImplementation(async (_cmd: string, onEvent: (e: any) => void) => {
      onEvent({ type: "line", stream: "stderr", text: "error: --> src/auth.rs:12:5 mismatched types" });
      onEvent({ type: "line", stream: "stdout", text: "see http://example.com:443/docs" });
      onEvent({ type: "exit", exit_code: 101, ok: false, timed_out: false, duration_ms: 30 });
      return true;
    });
    const user = userEvent.setup();
    render(<CommandRunner open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Test")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /Run/ }));
    await user.click(await screen.findByRole("button", { name: "src/auth.rs:12:5" }));
    expect(api.openInEditor).toHaveBeenCalledWith("/tmp/project/src/auth.rs", 12);
    expect(screen.queryByRole("button", { name: /example\.com/ })).toBeNull();
    expect(screen.getByText("exit 101")).toBeInTheDocument();
  });

  it("closing the runner stops the command", async () => {
    api.fetchProject.mockResolvedValue({ root: "/tmp/project", commands: [{ id: "t", label: "Test", command: "sleep 100" }] });
    let signal: AbortSignal | undefined;
    api.streamProjectCommand.mockImplementation(async (_cmd: string, _onEvent: (e: any) => void, _t?: number, s?: AbortSignal) => {
      signal = s;
      await new Promise(() => {});
      return true;
    });
    const user = userEvent.setup();
    const { unmount } = render(<CommandRunner open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Test")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /Run/ }));
    await waitFor(() => expect(signal).toBeDefined());
    expect(signal!.aborted).toBe(false);
    unmount();
    expect(signal!.aborted).toBe(true);
  });

  it("keeps only the latest lines of very long output", async () => {
    api.fetchProject.mockResolvedValue({ root: "/tmp/project", commands: [{ id: "t", label: "Test", command: "yes | head -n 12000" }] });
    api.streamProjectCommand.mockImplementation(async (_cmd: string, onEvent: (e: any) => void) => {
      for (let i = 1; i <= 12000; i++) onEvent({ type: "line", stream: "stdout", text: `line ${i}` });
      onEvent({ type: "exit", exit_code: 0, ok: true, timed_out: false, duration_ms: 5 });
      return true;
    });
    const user = userEvent.setup();
    render(<CommandRunner open onClose={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Test")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: /Run/ }));
    expect(await screen.findByText("line 12000")).toBeInTheDocument();
    expect(screen.queryByText("line 1")).toBeNull();
    expect(screen.getByText(/7,000 earlier lines not shown/)).toBeInTheDocument();
  });
});
