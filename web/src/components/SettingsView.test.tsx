import { describe, expect, it, vi, beforeEach } from "vitest";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { SettingsView } from "./SettingsView";
import type { Board, ProviderStatus } from "../lib/types";

vi.mock("../lib/api", () => ({
  apiAccess: () => ({ base: "http://127.0.0.1:4399", token: "" }),
  fetchConfig: vi.fn(async () => ({ ai: { base_url: "", model: "" } })),
  fetchHooks: vi.fn(async () => ({ installed: true })),
  fetchProject: vi.fn(async () => ({ root: "/tmp/project", is_git: true, setup: { complete: true } })),
  fetchProviders: vi.fn(async () => []),
  fetchProviderModels: vi.fn(async () => []),
  fetchSettings: vi.fn(async () => null),
  fetchModelSyncStatus: vi.fn(async () => ({
    success: true,
    syncedAt: new Date().toISOString(),
    autoSync: true,
    totalModels: 42,
    providers: [
      { id: "opencode", name: "OpenCode", available: true, count: 6, models: ["opencode/pulse-alpha-free"], source: "CLI" },
      { id: "claude-code", name: "Claude", available: true, count: 5, models: ["claude-3-7-sonnet"], source: "T3 Bridge" },
    ],
    customModels: {},
  })),
  syncAllModels: vi.fn(async () => ({
    success: true,
    syncedAt: new Date().toISOString(),
    autoSync: true,
    totalModels: 42,
    providers: [
      { id: "opencode", name: "OpenCode", available: true, count: 6, models: ["opencode/pulse-alpha-free"], source: "CLI" },
    ],
    customModels: {},
  })),
  addCustomModel: vi.fn(async () => ["custom-model-1"]),
  removeCustomModel: vi.fn(async () => []),
  updateModelAutoSync: vi.fn(async (auto) => auto),
  ping: vi.fn(async () => ({ status: "ok", timestamp: "", version: "0.0.0-test", uptime_seconds: 0 })),
  probeProvider: vi.fn(async () => null),
  saveSettings: vi.fn(async () => null),
  validateBoards: vi.fn(async () => ({ all_valid: true })),
}));

const desktopMock = vi.hoisted(() => ({
  isDesktop: vi.fn(() => false),
  openExternalUrl: vi.fn(async () => true),
  openLogs: vi.fn(async () => true),
  openProviderLogin: vi.fn(async (_provider: string) => true),
  openTerminal: vi.fn(async () => true),
}));

vi.mock("../lib/desktop", () => desktopMock);

const themeMock = vi.hoisted(() => ({
  railOrder: ["chat", "review", "projects", "hub", "board"],
  hidden: ["board"],
  moveSurface: vi.fn(),
  toggleSurface: vi.fn(),
  setAppearance: vi.fn(),
  setRailStyle: vi.fn(),
  setAccent: vi.fn(),
  setTheme: vi.fn(),
  reset: vi.fn(),
}));

vi.mock("../lib/theme", () => {
  return {
    THEMES: [{ id: "black", label: "Black", hint: "Pure black" }],
    ACCENT_IDS: ["mono"],
    accentLabel: () => "Mono",
    accentColor: () => "#ffffff",
    parseAppearance: () => null,
    shareUrl: () => "http://localhost:4321/?preset=abc#/chat",
    useTheme: () => ({
      ...themeMock,
      theme: "black",
      accent: "mono",
      railStyle: "icons",
    }),
  };
});

vi.mock("../lib/hashnav", () => ({
  navigate: vi.fn(),
}));

const board: Board = {
  title: "dev",
  description: "",
  columns: [
    { id: "todo", name: "Todo" },
    { id: "doing", name: "Doing" },
  ],
  cards: [],
};

function provider(overrides: Partial<ProviderStatus> = {}): ProviderStatus {
  return {
    id: "opencode",
    name: "OpenCode",
    available: true,
    command: "opencode",
    capabilities: {
      plan: true,
      build: true,
      read_only: true,
      streaming: true,
      worktree: true,
    },
    ...overrides,
  } as ProviderStatus;
}

beforeEach(() => {
  vi.clearAllMocks();
  desktopMock.isDesktop.mockReturnValue(false);
  desktopMock.openProviderLogin.mockResolvedValue(true);
});

describe("SettingsView", () => {
  it("keeps focus while typing a board title", async () => {
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    const title = screen.getByRole("textbox", { name: "Title" });
    await user.click(title);
    await user.type(title, "X");

    expect(title).toHaveFocus();
    expect(title).toHaveValue("devX");
  });

  it("saves the edited title once", async () => {
    const user = userEvent.setup();
    const onSaveBoard = vi.fn();
    render(<SettingsView board={board} onSaveBoard={onSaveBoard} />);

    const title = screen.getByRole("textbox", { name: "Title" });
    await user.clear(title);
    await user.type(title, "Release");
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    expect(onSaveBoard).toHaveBeenCalledTimes(1);
    expect(onSaveBoard.mock.calls[0][0].title).toBe("Release");
  });

  it("shows each settings section exactly once", async () => {
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /Diagnostics/ }));
    expect(await screen.findByRole("heading", { name: "Remote access" })).toBeInTheDocument();
    expect(screen.getAllByRole("heading", { name: "Remote access" })).toHaveLength(1);
    expect(screen.getAllByRole("heading", { name: "Diagnostics" })).toHaveLength(1);
  });

  it("offers connect and verify only for providers that need sign-in", async () => {
    const { fetchProviders } = await import("../lib/api");
    vi.mocked(fetchProviders).mockResolvedValue([
      provider({ id: "claude-code", name: "Claude Code", authenticated: false, auth_command: "claude auth login" }),
      provider({ id: "codex", name: "Codex", authenticated: true }),
      provider({ id: "gemini", name: "Gemini", available: false, command: "gemini" }),
    ]);
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /Agents/ }));
    const claude = await screen.findByText("Claude Code");
    const row = claude.closest(".settings-agent") as HTMLElement;
    expect(within(row).getByRole("button", { name: "Connect" })).toBeInTheDocument();
    expect(within(row).getByRole("button", { name: "Verify" })).toBeInTheDocument();
    expect(within(row).getByText("Sign-in needed")).toBeInTheDocument();

    const codex = screen.getByText("Codex").closest(".settings-agent") as HTMLElement;
    expect(within(codex).queryByRole("button", { name: "Connect" })).not.toBeInTheDocument();
    expect(within(codex).getByText("Connected")).toBeInTheDocument();

    const gemini = screen.getByText("Gemini").closest(".settings-agent") as HTMLElement;
    expect(within(gemini).getByText("Not installed")).toBeInTheDocument();
    expect(within(gemini).queryByRole("button", { name: "Verify" })).not.toBeInTheDocument();
  });

  it("verifies a provider and confirms it is ready", async () => {
    const { fetchProviders, probeProvider } = await import("../lib/api");
    vi.mocked(fetchProviders).mockResolvedValue([
      provider({ id: "claude-code", name: "Claude Code", authenticated: false, auth_command: "claude auth login" }),
    ]);
    vi.mocked(probeProvider).mockResolvedValue(
      provider({ id: "claude-code", name: "Claude Code", authenticated: true, selectable: true }),
    );
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /Agents/ }));
    await user.click(await screen.findByRole("button", { name: "Verify" }));

    expect(probeProvider).toHaveBeenCalledWith("claude-code");
    expect(await screen.findByText(/is connected/i)).toBeInTheDocument();
    expect(screen.getByText("In thread pickers")).toBeInTheDocument();
  });

  it("passes only provider.id to openProviderLogin when connecting in desktop mode", async () => {
    desktopMock.isDesktop.mockReturnValue(true);
    const { fetchProviders } = await import("../lib/api");
    vi.mocked(fetchProviders).mockResolvedValue([
      provider({ id: "claude-code", name: "Claude Code", authenticated: false, auth_command: "claude auth login" }),
    ]);
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /Agents/ }));
    await user.click(await screen.findByRole("button", { name: "Connect" }));

    expect(desktopMock.openProviderLogin).toHaveBeenCalledTimes(1);
    expect(desktopMock.openProviderLogin).toHaveBeenCalledWith("claude-code");
  });

  it("renders the MCP section with Bark MCP server and client snippet generator", async () => {
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /^MCP/ }));
    expect(await screen.findByRole("heading", { name: "Bark MCP Server" })).toBeInTheDocument();
    expect(screen.getByText("barkcli mcp")).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Client Configuration Generator" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy Snippet" })).toBeInTheDocument();
  });

  it("renders the Updates section with current version and check for updates button", async () => {
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /^Updates/ }));
    expect(await screen.findByRole("heading", { name: "Software Version" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Check for updates" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Release Channel" })).toBeInTheDocument();
  });

  it("renders the General, API Keys, and Terminal sections", async () => {
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /^General/ }));
    expect(await screen.findByRole("heading", { name: "Default Code Editor" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^API Keys/ }));
    expect(await screen.findByRole("heading", { name: "Cloud Model Providers" })).toBeInTheDocument();
    expect(screen.getByText("Anthropic API Key")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^Terminal/ }));
    expect(await screen.findByRole("heading", { name: "Shell Environment" })).toBeInTheDocument();
    expect(screen.getByText("Terminal Preview")).toBeInTheDocument();
  });

  it("loads the server copy of settings over the local cache", async () => {
    const { fetchSettings } = await import("../lib/api");
    localStorage.setItem(
      "barkcli-settings-general-v1",
      JSON.stringify({ defaultEditor: "terminal", notifications: true })
    );
    vi.mocked(fetchSettings).mockResolvedValue({
      general: { defaultEditor: "cursor", notifications: false, autoSave: true, telemetry: false },
      apiKeys: {
        anthropicKey: "",
        openaiKey: "",
        geminiKey: "",
        openrouterKey: "",
        ollamaEndpoint: "http://127.0.0.1:11434",
        defaultBackend: "",
        defaultModel: "",
      },
      terminal: {
        shell: "/bin/zsh",
        fontFamily: "JetBrains Mono",
        fontSize: 13,
        lineHeight: 1.5,
        cursorStyle: "block",
        envVars: [],
      },
      mcpServers: [],
    });

    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);
    await user.click(screen.getByRole("button", { name: /^General/ }));

    const editor = (await screen.findByRole("combobox", {
      name: /Default Code Editor|Editor/i,
    })) as HTMLSelectElement;
    await waitFor(() => expect(editor.value).toBe("cursor"));
  });

  it("persists a change to the server instead of only localStorage", async () => {
    const { saveSettings } = await import("../lib/api");
    const user = userEvent.setup();
    render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

    await user.click(screen.getByRole("button", { name: /^General/ }));
    const editor = (await screen.findByRole("combobox", {
      name: /Default Code Editor|Editor/i,
    })) as HTMLSelectElement;
    await user.selectOptions(editor, "sublime");

    await waitFor(() => expect(saveSettings).toHaveBeenCalled(), { timeout: 2000 });
    const calls = vi.mocked(saveSettings).mock.calls;
    const sent = calls[calls.length - 1][0];
    expect(sent.general.defaultEditor).toBe("sublime");
  });
  it("lets users arrange and hide left-rail destinations from Appearance", async () => {
    const user = userEvent.setup();
    render(<SettingsView initialSection="appearance" />);

    expect(screen.getByText("Left navigation")).toBeInTheDocument();

    // Projects is a destination like any other, so it is customizable too.
    const hideProjects = screen.getByRole("button", { name: "Hide Projects" });
    expect(hideProjects).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Move Review down" }));
    expect(themeMock.moveSurface).toHaveBeenCalledWith("review", 1);

    await user.click(hideProjects);
    expect(themeMock.toggleSurface).toHaveBeenCalledWith("projects");

    // A hidden destination stays listed so it can be brought back.
    expect(screen.getByRole("button", { name: "Show Board" })).toBeInTheDocument();
  });

  it("renders the AI Model Registry & Market Sync section and triggers sync", async () => {
    const { syncAllModels } = await import("../lib/api");
    const user = userEvent.setup();
    render(<SettingsView initialSection="updates" />);

    expect(await screen.findByText("AI Model Registry & Market Sync")).toBeInTheDocument();
    expect(screen.getByText("Live Sync Active")).toBeInTheDocument();
    expect(screen.getByText("42 AI Models Available")).toBeInTheDocument();

    const syncButton = screen.getByRole("button", { name: /Sync models now/i });
    expect(syncButton).toBeInTheDocument();
    await user.click(syncButton);

    expect(syncAllModels).toHaveBeenCalled();
  });

  it("collapses sidebar into an AccessibleDialog drawer below 768px", async () => {
    Object.defineProperty(window, "matchMedia", {
      writable: true,
      configurable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: true,
        media: query,
        onchange: null,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
        addListener: vi.fn(),
        removeListener: vi.fn(),
        dispatchEvent: vi.fn(),
      })),
    });

    try {
      const user = userEvent.setup();
      render(<SettingsView board={board} onSaveBoard={vi.fn()} />);

      // Inline sidebar is omitted on narrow viewports
      expect(screen.queryByRole("navigation", { name: "Settings sections" })).not.toBeInTheDocument();

      const trigger = screen.getByRole("button", { name: "Settings sections" });
      expect(trigger).toHaveAttribute("aria-expanded", "false");
      expect(trigger).toHaveAttribute("aria-controls", "settings-sections-drawer");

      await user.click(trigger);

      const dialog = screen.getByRole("dialog", { name: "Settings sections" });
      expect(dialog).toHaveAttribute("aria-modal", "true");
      expect(within(dialog).getByPlaceholderText("Search settings...")).toBeInTheDocument();

      await user.click(within(dialog).getByRole("button", { name: /Appearance/i }));

      expect(screen.queryByRole("dialog", { name: "Settings sections" })).not.toBeInTheDocument();
      expect(screen.getByRole("heading", { name: "Appearance" })).toBeInTheDocument();
    } finally {
      delete (window as { matchMedia?: unknown }).matchMedia;
    }
  });
});
