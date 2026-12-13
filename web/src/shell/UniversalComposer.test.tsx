import { describe, expect, it, vi } from "vitest";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { UniversalComposer } from "./UniversalComposer";

const {
  createThread,
  fetchProviders,
  fetchProviderModels,
  fetchRoles,
  startThreadChat,
  startThreadBuild,
  getVoiceStatus,
  startVoiceRecording,
  stopVoiceRecording,
  cancelVoiceRecording,
} = vi.hoisted(() => ({
  createThread: vi.fn(),
  fetchProviders: vi.fn(async () => [
    { id: "opencode", name: "OpenCode", available: true, authenticated: true },
  ]),
  fetchProviderModels: vi.fn(async () => []),
  fetchRoles: vi.fn(async () => []),
  startThreadChat: vi.fn(),
  startThreadBuild: vi.fn(async () => ({ id: "run_1" })),
  getVoiceStatus: vi.fn(async () => ({ supported: true, recording: false })),
  startVoiceRecording: vi.fn(async () => true),
  stopVoiceRecording: vi.fn(async () => ({ text: "" })),
  cancelVoiceRecording: vi.fn(async () => {}),
}));
vi.mock("../lib/api", () => ({
  createThread,
  fetchProviders,
  fetchProviderModels,
  fetchRoles,
  startThreadChat,
  startThreadBuild,
  getVoiceStatus,
  startVoiceRecording,
  stopVoiceRecording,
  cancelVoiceRecording,
}));

describe("UniversalComposer", () => {
  it("starts an intent with the selected defaults", async () => {
    createThread.mockResolvedValue({ thread_id: "thread-1" });
    const onCreated = vi.fn();
    const onClose = vi.fn();
    const user = userEvent.setup();
    render(
      <UniversalComposer
        isOpen
        onClose={onClose}
        onCreated={onCreated}
        boardName="dev"
      />
    );

    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    await user.type(screen.getByTestId("thread-composer"), "Make the demo real");
    await waitFor(() =>
      expect(screen.getByTestId("composer-submit")).toBeEnabled()
    );
    await user.click(screen.getByTestId("composer-submit"));

    await waitFor(() => expect(createThread).toHaveBeenCalledTimes(1));
    expect(createThread).toHaveBeenCalledWith({
      text: "Make the demo real",
      kind: "feature",
      backend: "opencode",
      model: undefined,
      mode: "build",
      board: "dev",
    });
    expect(startThreadBuild).toHaveBeenCalledWith("thread-1", expect.objectContaining({
      provider: "opencode", prompt: "Make the demo real", board: "dev",
    }));
    expect(onClose).toHaveBeenCalled();
    expect(onCreated).toHaveBeenCalledWith("thread-1");
  });

  it("keeps the dialog open and explains a failed start", async () => {
    createThread.mockResolvedValue(null);
    const user = userEvent.setup();
    render(<UniversalComposer isOpen initialMode="plan_first" onClose={vi.fn()} onCreated={vi.fn()} />);

    await user.type(screen.getByTestId("thread-composer"), "A failing intent");
    await user.click(screen.getByRole("button", { name: "Prepare plan" }));

    expect(
      await screen.findByText(
        "Could not create the thread. Check the server and try again."
      )
    ).toBeInTheDocument();
  });

  it("starts a read-only conversation in ask mode", async () => {
    createThread.mockResolvedValue({ thread_id: "thread-chat" });
    startThreadChat.mockResolvedValue({ ok: true, turn_id: "chat_1" });
    const user = userEvent.setup();
    render(
      <UniversalComposer isOpen onClose={vi.fn()} onCreated={vi.fn()} boardName="dev" />
    );

    await user.type(screen.getByTestId("thread-composer"), "Where is auth?");
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Ask/ }));
    await waitFor(() =>
      expect(screen.getByTestId("composer-submit")).toBeEnabled()
    );
    await user.click(screen.getByTestId("composer-submit"));

    await waitFor(() => expect(createThread).toHaveBeenCalled());
    expect(createThread).toHaveBeenCalledWith(
      expect.objectContaining({ mode: "chat", board: "dev" })
    );
    expect(startThreadChat).toHaveBeenCalledWith("thread-chat", {
      text: "Where is auth?",
      provider: "opencode",
      model: undefined,
      board: "dev",
      skip_user_event: true,
    });
  });

  it("dismisses with Escape", async () => {
    const onClose = vi.fn();
    const user = userEvent.setup();
    render(<UniversalComposer isOpen onClose={onClose} onCreated={vi.fn()} />);

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalled();
  });

  it("retries a failed build start in the same saved thread and preserves the prompt", async () => {
    createThread.mockResolvedValue({ thread_id: "saved-thread" });
    startThreadBuild.mockRejectedValueOnce(new Error("The selected provider is unavailable"));
    const onCreated = vi.fn();
    const user = userEvent.setup();
    render(<UniversalComposer isOpen onClose={vi.fn()} onCreated={onCreated} boardName="dev" />);
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    await user.type(screen.getByTestId("thread-composer"), "Implement this feature");
    await waitFor(() => expect(screen.getByTestId("composer-submit")).toBeEnabled());
    await user.click(screen.getByTestId("composer-submit"));
    expect(await screen.findByRole("alert")).toHaveTextContent("selected provider is unavailable");
    expect(screen.getByTestId("thread-composer")).toHaveValue("Implement this feature");
    expect(onCreated).not.toHaveBeenCalled();
    await user.click(screen.getByTestId("composer-submit"));
    await waitFor(() => expect(onCreated).toHaveBeenCalledWith("saved-thread"));
    expect(createThread).toHaveBeenCalledTimes(1);
  });
  it("keeps mode choices tucked away and preserves newline and IME input", async () => {
    createThread.mockResolvedValue({ thread_id: "compact-thread" });
    const user = userEvent.setup();
    const { container } = render(<UniversalComposer isOpen inline onClose={vi.fn()} onCreated={vi.fn()} />);
    const composer = screen.getByTestId("thread-composer");
    expect(screen.getByRole("combobox", { name: "Composer mode" })).toHaveTextContent("Ask");
    expect(screen.queryByRole("option")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Ask" })).not.toBeInTheDocument();
    expect(container.querySelector(".composer-hint")).toBeNull();
    await user.type(composer, "First line");
    await user.keyboard("{Shift>}{Enter}{/Shift}");
    await user.type(composer, "Second line");
    expect(composer).toHaveValue("First line\nSecond line");
    fireEvent.keyDown(composer, { key: "Enter", isComposing: true });
    expect(createThread).not.toHaveBeenCalled();
    // submit via click (Build is explicit now; default is Ask)
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    await waitFor(() => expect(screen.getByTestId("composer-submit")).toBeEnabled());
    await user.click(screen.getByTestId("composer-submit"));
    await waitFor(() => expect(createThread).toHaveBeenCalledWith(expect.objectContaining({ text: "First line\nSecond line" })));
  });

  it("starts in the open project and offers a no-project thread", async () => {
    const user = userEvent.setup();
    render(
      <UniversalComposer
        isOpen
        inline
        onClose={vi.fn()}
        onCreated={vi.fn()}
        boardName="dev"
        projectName="barkcli"
        projectRoot="/projects/barkcli"
        projectBranch="main"
      />
    );
    // Default is Ask (fast, no worktree). Switch to Build for the build heading.
    await user.click(screen.getByRole("combobox", { name: "Composer mode" }));
    await user.click(screen.getByRole("option", { name: /^Build/ }));
    expect(
      screen.getByRole("heading", { name: "What should we build in barkcli?" })
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /barkcli/ })).toBeInTheDocument();
    expect(screen.getByText("main")).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Workspace strategy" })).toHaveTextContent(
      "Project root"
    );

    await user.click(screen.getByRole("button", { name: "or start without a project" }));
    expect(
      screen.getByRole("heading", { name: "What should we build?" })
    ).toBeInTheDocument();
    // Scratch threads have no checkout to isolate, so the strategy is gone.
    expect(screen.queryByRole("combobox", { name: "Workspace strategy" })).not.toBeInTheDocument();
  });

});
