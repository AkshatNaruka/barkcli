import React, { useEffect, useMemo, useRef, useState } from "react";
import type { Board as BoardType, ProviderStatus } from "../lib/types";
import {
  apiAccess,
  fetchConfig,
  fetchHooks,
  fetchProject,
  fetchProviders,
  fetchProviderModels,
  fetchSettings,
  fetchModelSyncStatus,
  syncAllModels,
  addCustomModel,
  removeCustomModel,
  updateModelAutoSync,
  ping,
  probeOllama,
  saveSettings,
  validateBoards,
  type BoardConfig,
  type ModelSyncReport,
} from "../lib/api";
import { isDesktop, openExternalUrl, openLogs, openTerminal } from "../lib/desktop";
import { THEMES, ACCENT_IDS, accentLabel, accentColor, parseAppearance, shareUrl, useTheme } from "../lib/theme";
import { SURFACES } from "../lib/surfaces";
import { navigate } from "../lib/hashnav";
import { Icon, type IconName } from "./Icon";
import { AccessibleDialog } from "./AccessibleDialog";
import { useIsNarrowViewport } from "../lib/useMediaQuery";
import { ProviderIcon } from "./ProviderIcon";
import { isWorkingProvider, providerBlockReason } from "../lib/providerStatus";
import { useProviderAuth } from "../lib/useProviderAuth";
import { ProjectsSettings } from "./ProjectsSettings";
import { WorktreesSettings } from "./WorktreesSettings";
import {
  BARK_MCP_TOOLS,
  generateClientMcpSnippet,
  loadMcpServers,
  saveMcpServers,
  type McpClientType,
  type McpServerConfig,
} from "../lib/mcp";
import {
  CURRENT_VERSION,
  compareSemver,
  fetchReleases,
  loadUpdatePreferences,
  saveUpdatePreferences,
  type ReleaseInfo,
  type UpdateChannel,
  type UpdatePreferences,
} from "../lib/updater";
import {
  cacheSettings,
  loadGeneralSettings,
  saveGeneralSettings,
  loadApiKeySettings,
  saveApiKeySettings,
  loadTerminalSettings,
  saveTerminalSettings,
  type GeneralSettings,
  type ApiKeySettings,
  type TerminalSettings,
} from "../lib/appSettings";

export type SettingsSection =
  | "projects"
  | "general"
  | "appearance"
  | "agents"
  | "mcp"
  | "keys"
  | "terminal"
  | "updates"
  | "project"
  | "worktrees"
  | "diagnostics";

const SECTIONS: Array<{
  id: SettingsSection;
  label: string;
  icon: IconName;
  hint: string;
}> = [
  { id: "projects", label: "Projects", icon: "folder", hint: "Workspaces and repositories" },
  { id: "general", label: "General", icon: "sliders", hint: "Editor, notifications, and telemetry" },
  { id: "appearance", label: "Appearance", icon: "palette", hint: "Theme, accent, and the left rail" },
  { id: "agents", label: "Agents", icon: "robot", hint: "CLI readiness and sign-in" },
  { id: "mcp", label: "MCP", icon: "layers", hint: "Protocols, tools, and client configs" },
  { id: "keys", label: "API Keys", icon: "key", hint: "LLM credentials and local models" },
  { id: "terminal", label: "Terminal", icon: "terminal", hint: "Shell, font, and environment" },
  { id: "updates", label: "Updates", icon: "download", hint: "Releases and auto-download" },
  { id: "project", label: "Board", icon: "board", hint: "Columns and task workflow" },
  { id: "worktrees", label: "Worktrees", icon: "branch", hint: "Agent checkouts and disk space" },
  { id: "diagnostics", label: "Diagnostics", icon: "pulse", hint: "Health, logs, and access" },
];

const SECTION_GROUPS: Array<{
  name: string;
  ids: SettingsSection[];
}> = [
  {
    name: "General",
    ids: ["general", "appearance", "projects"],
  },
  {
    name: "Agents & AI",
    ids: ["agents", "mcp", "keys"],
  },
  {
    name: "Workspace",
    ids: ["project", "worktrees", "terminal"],
  },
  {
    name: "System",
    ids: ["updates", "diagnostics"],
  },
];


function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) return navigator.clipboard.writeText(text);
  return new Promise((resolve, reject) => {
    try {
      const area = document.createElement("textarea");
      area.value = text;
      area.style.position = "fixed";
      area.style.opacity = "0";
      document.body.appendChild(area);
      area.select();
      document.execCommand("copy");
      area.remove();
      resolve();
    } catch (error) {
      reject(error);
    }
  });
}

function Section({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: React.ReactNode;
}) {
  return (
    <section className="settings-section">
      <header>
        <h3>{title}</h3>
        {description && <p>{description}</p>}
      </header>
      {children}
    </section>
  );
}

function providerState(provider: ProviderStatus): { label: string; tone: string } {
  if (isWorkingProvider(provider)) return { label: "Connected", tone: "ready" };
  const label = providerBlockReason(provider);
  if (label === "Not installed") return { label, tone: "off" };
  if (label === "Detected, not runnable yet") return { label, tone: "idle" };
  return { label, tone: "warn" };
}

/** Providers are grouped by what the user can do next, not by install order. */
function providerGroup(provider: ProviderStatus): { key: string; label: string; order: number } {
  if (isWorkingProvider(provider)) return { key: "ready", label: "Connected", order: 0 };
  switch (provider.blocked_reason) {
    case "not_installed":
      return { key: "missing", label: "Not installed", order: 4 };
    case "not_runnable":
      return { key: "probe", label: "Detected, not runnable", order: 3 };
    case "auth_unknown":
      return { key: "unknown", label: "Sign-in not confirmed", order: 2 };
    default:
      if (!provider.available) return { key: "missing", label: "Not installed", order: 4 };
      if (provider.runnable === false) return { key: "probe", label: "Detected, not runnable", order: 3 };
      return { key: "signin", label: "Sign in to use", order: 1 };
  }
}

export function SettingsView({
  board,
  onSaveBoard,
  initialSection,
  onClose,
}: {
  board?: BoardType | null;
  onSaveBoard?: (b: BoardType) => void;
  initialSection?: SettingsSection;
  onClose?: () => void;
}) {
  const isNarrow = useIsNarrowViewport();
  const [navDrawerOpen, setNavDrawerOpen] = useState(false);
  const [section, setSection] = useState<SettingsSection>(
    initialSection || (board ? "project" : "projects")
  );
  const [searchQuery, setSearchQuery] = useState("");

  useEffect(() => {
    if (!isNarrow) setNavDrawerOpen(false);
  }, [isNarrow]);

  useEffect(() => {
    if (initialSection) setSection(initialSection);
  }, [initialSection]);


  const [title, setTitle] = useState(board?.title || "");
  const [description, setDescription] = useState(board?.description || "");
  const [cols, setCols] = useState(
    board ? board.columns.map((c) => ({ id: c.id, name: c.name })) : []
  );
  const [ai, setAi] = useState<BoardConfig["ai"] | null>(null);
  const app = useTheme();
  const { theme, setTheme } = app;
  const [savedMsg, setSavedMsg] = useState<string | null>(null);
  const providerAuth = useProviderAuth();
  const {
    providers,
    loading: providersBusy,
    busyId: authBusy,
    waitingId,
    note: authNote,
    refresh: loadProviders,
    connect: authenticate,
    verify: verifyProvider,
    stopWaiting,
  } = providerAuth;
  const [diagnostics, setDiagnostics] = useState<any | null>(null);
  const [diagnosticsBusy, setDiagnosticsBusy] = useState(false);
  const [settingsReady, setSettingsReady] = useState(false);
  const persistedSignature = useRef<string | null>(null);
  const [serverVersion, setServerVersion] = useState(CURRENT_VERSION);
  const [serverBuild, setServerBuild] = useState<string | null>(null);

  // General Settings State
  const [general, setGeneral] = useState<GeneralSettings>(loadGeneralSettings);

  // Appearance sharing
  const [appearanceCopied, setAppearanceCopied] = useState<string | null>(null);
  const [appearanceImportOpen, setAppearanceImportOpen] = useState(false);
  const [appearanceImport, setAppearanceImport] = useState("");
  const [appearanceImportError, setAppearanceImportError] = useState<string | null>(null);
  const visibleRail = app.railOrder.filter((id) => !app.hidden.includes(id));
  const appearanceNow = {
    theme: app.theme,
    accent: app.accent,
    railStyle: app.railStyle,
    railOrder: app.railOrder,
    hidden: app.hidden,
  };
  const flashAppearance = (label: string) => {
    setAppearanceCopied(label);
    window.setTimeout(() => setAppearanceCopied(null), 1600);
  };

  // MCP State
  const [mcpServers, setMcpServers] = useState<McpServerConfig[]>(loadMcpServers);
  const [selectedClient, setSelectedClient] = useState<McpClientType>("claude");
  const [copiedMcp, setCopiedMcp] = useState(false);
  const [showToolsList, setShowToolsList] = useState(false);
  const [showAddMcp, setShowAddMcp] = useState(false);
  const [newMcpName, setNewMcpName] = useState("");
  const [newMcpCommand, setNewMcpCommand] = useState("npx");
  const [newMcpArgs, setNewMcpArgs] = useState("");
  const [newMcpDesc, setNewMcpDesc] = useState("");
  const [newMcpTransport, setNewMcpTransport] = useState<"stdio" | "sse">("stdio");

  // Updates State
  const [updatePrefs, setUpdatePrefs] = useState<UpdatePreferences>(loadUpdatePreferences);
  const [updateStatus, setUpdateStatus] = useState<
    "idle" | "checking" | "up-to-date" | "available" | "downloading" | "ready" | "error"
  >("idle");
  const [latestRelease, setLatestRelease] = useState<ReleaseInfo | null>(null);
  const [copiedCliInstall, setCopiedCliInstall] = useState(false);

  // API Keys State
  const [apiKeys, setApiKeys] = useState<ApiKeySettings>(loadApiKeySettings);
  const [defaultModels, setDefaultModels] = useState<string[]>([]);
  const [showKey, setShowKey] = useState<Record<string, boolean>>({});
  const [ollamaTesting, setOllamaTesting] = useState(false);
  const [ollamaStatus, setOllamaStatus] = useState<string | null>(null);

  // Terminal Settings State
  const [terminal, setTerminal] = useState<TerminalSettings>(loadTerminalSettings);
  const [newEnvKey, setNewEnvKey] = useState("");
  const [newEnvVal, setNewEnvVal] = useState("");

  // Model Sync & Auto-Update State
  const [modelSyncReport, setModelSyncReport] = useState<ModelSyncReport | null>(null);
  const [isSyncingModels, setIsSyncingModels] = useState(false);
  const [modelSyncMsg, setModelSyncMsg] = useState<string | null>(null);
  const [expandedProvider, setExpandedProvider] = useState<string | null>(null);
  const [customModelInputs, setCustomModelInputs] = useState<Record<string, string>>({});

  const refreshModelSync = async () => {
    try {
      const rep = await fetchModelSyncStatus();
      if (rep) setModelSyncReport(rep);
    } catch {}
  };

  const handleSyncModels = async () => {
    setIsSyncingModels(true);
    setModelSyncMsg("Scanning local CLIs, T3 cache bridge, and provider registries…");
    try {
      const rep = await syncAllModels();
      if (rep) {
        setModelSyncReport(rep);
        setModelSyncMsg(`Synced ${rep.totalModels} models across ${rep.providers.length} providers.`);
        if (apiKeys.defaultBackend) {
          void fetchProviderModels(apiKeys.defaultBackend).then((m) => setDefaultModels(m));
        }
      } else {
        setModelSyncMsg("Model sync completed.");
      }
    } catch (e: any) {
      setModelSyncMsg(`Sync error: ${e?.message ?? "unknown error"}`);
    } finally {
      setIsSyncingModels(false);
      window.setTimeout(() => setModelSyncMsg(null), 4000);
    }
  };

  const handleToggleAutoSync = async (enabled: boolean) => {
    const updated = await updateModelAutoSync(enabled);
    if (modelSyncReport) {
      setModelSyncReport({ ...modelSyncReport, autoSync: updated });
    }
  };

  const handleAddCustomModel = async (providerId: string) => {
    const model = customModelInputs[providerId]?.trim();
    if (!model) return;
    const res = await addCustomModel(providerId, model);
    if (res) {
      setCustomModelInputs((prev) => ({ ...prev, [providerId]: "" }));
      await refreshModelSync();
      if (apiKeys.defaultBackend === providerId) {
        setDefaultModels(res);
      }
    }
  };

  const handleRemoveCustomModel = async (providerId: string, model: string) => {
    const res = await removeCustomModel(providerId, model);
    if (res) {
      await refreshModelSync();
      if (apiKeys.defaultBackend === providerId) {
        setDefaultModels(res);
      }
    }
  };

  useEffect(() => {
    void refreshModelSync();
    if (board) {
      setTitle(board.title);
      setDescription(board.description || "");
      setCols(board.columns.map((c) => ({ id: c.id, name: c.name })));
    }
  }, [board?.title, board?.description, board?.columns]);

  useEffect(() => {
    fetchConfig().then((c) => setAi(c?.ai ?? null)).catch(() => setAi(null));
    void ping()
      .then((payload) => {
        if (payload?.version) setServerVersion(payload.version);
        setServerBuild(payload?.build || null);
      })
      .catch(() => {});
    void fetchSettings()
      .then((stored) => {
        if (!stored) return;
        // Server copy is authoritative; the local cache keeps synchronous
        // readers (editor open, composer defaults) working.
        setGeneral(stored.general);
        setApiKeys(stored.apiKeys);
        setTerminal(stored.terminal);
        if (Array.isArray(stored.mcpServers) && stored.mcpServers.length > 0) {
          setMcpServers(stored.mcpServers as McpServerConfig[]);
          saveMcpServers(stored.mcpServers as McpServerConfig[]);
        }
        cacheSettings(stored);
        // Record what the server already holds so the save effect below skips
        // the mount-time no-op.
        persistedSignature.current = JSON.stringify({
          general: stored.general,
          apiKeys: stored.apiKeys,
          terminal: stored.terminal,
          mcpServers: stored.mcpServers,
        });
      })
      .catch(() => {})
      .finally(() => setSettingsReady(true));
  }, []);

  // Persist to the server once the initial load has landed. The server applies
  // these values to agent processes, so a failed save must be visible — but a
  // no-op mount must not rewrite the file or warn when nothing changed.
  useEffect(() => {
    if (!settingsReady) return;
    const payload = { general, apiKeys, terminal, mcpServers } as any;
    const signature = JSON.stringify(payload);
    if (persistedSignature.current === signature) return;
    const timer = window.setTimeout(() => {
      void saveSettings(payload).then((saved) => {
        if (saved) {
          persistedSignature.current = JSON.stringify(saved);
          cacheSettings(saved as any);
        } else {
          notify("Could not save settings — is the local server running?");
        }
      });
    }, 400);
    return () => window.clearTimeout(timer);
  }, [settingsReady, general, apiKeys, terminal, mcpServers]);

  useEffect(() => {
    if (!apiKeys.defaultBackend) {
      setDefaultModels([]);
      return;
    }
    let cancelled = false;
    void fetchProviderModels(apiKeys.defaultBackend)
      .then((models) => {
        if (!cancelled) setDefaultModels(models);
      })
      .catch(() => {
        if (!cancelled) setDefaultModels([]);
      });
    return () => {
      cancelled = true;
    };
  }, [apiKeys.defaultBackend]);

  const notify = (msg: string) => {
    setSavedMsg(msg);
    window.setTimeout(() => setSavedMsg(null), 2800);
  };

  const normalized = useMemo(
    () =>
      cols.map((column) => ({
        id: column.id,
        name: column.name.trim() || column.id,
      })),
    [cols]
  );

  const dirty = Boolean(
    board &&
      (title.trim() !== board.title ||
        (description.trim() || "") !== (board.description || "") ||
        JSON.stringify(normalized) !==
          JSON.stringify(board.columns.map((column) => ({ id: column.id, name: column.name }))))
  );

  const saveBoard = () => {
    if (!board || !onSaveBoard) return;
    const cleanTitle = title.trim();
    if (!cleanTitle) return;

    const columnMap = new Map<string, string>();
    for (const column of normalized) columnMap.set(column.id, column.name);

    const fallbackColumn = normalized[0]?.id || "todo";
    const nextCards = board.cards.map((card) =>
      columnMap.has(card.column) ? card : { ...card, column: fallbackColumn }
    );

    const nextBoard: BoardType = {
      ...board,
      title: cleanTitle,
      description: description.trim(),
      columns: normalized,
      cards: nextCards,
    };
    onSaveBoard(nextBoard);
    notify("Board updated");
  };

  const resetBoard = () => {
    if (!board) return;
    setTitle(board.title);
    setDescription(board.description || "");
    setCols(board.columns.map((c) => ({ id: c.id, name: c.name })));
  };

  const addColumn = () => {
    const rawId = `col-${Date.now().toString(36)}`;
    setCols((current) => [...current, { id: rawId, name: "New column" }]);
  };

  const removeColumn = (id: string) => {
    if (cols.length <= 1) return;
    setCols((current) => current.filter((column) => column.id !== id));
  };

  const runDiagnostics = async () => {
    setDiagnosticsBusy(true);
    try {
      const [proj, val, prov, hks, health, access] = await Promise.all([
        fetchProject().catch((e) => ({ error: String(e) })),
        validateBoards().catch((e) => ({ error: String(e) })),
        fetchProviders().catch(() => []),
        fetchHooks().catch(() => ({ installed: false })),
        ping().catch(() => null),
        Promise.resolve(apiAccess()),
      ]);
      setDiagnostics({
        project: proj,
        validation: val,
        providers: prov,
        hooks: hks,
        // `health` is the server's real liveness payload; `access.base` is the
        // URL, which used to be shown under a "version" label.
        ping: {
          version: health?.version || "",
          uptime: health?.uptime_seconds ?? null,
          base: access.base,
        },
      });
    } finally {
      setDiagnosticsBusy(false);
    }
  };

  const copyDiagnostics = async () => {
    if (!diagnostics) return;
    try {
      await navigator.clipboard.writeText(JSON.stringify(diagnostics, null, 2));
      notify("Copied diagnostics JSON");
    } catch {
      notify("Failed to copy");
    }
  };

  const copyRemoteUrl = async () => {
    const url = apiAccess().base;
    try {
      await navigator.clipboard.writeText(url);
      notify("Copied server URL");
    } catch {
      notify("Failed to copy");
    }
  };

  // General settings handlers
  const updateGeneral = (patch: Partial<GeneralSettings>) => {
    setGeneral((prev) => {
      const next = { ...prev, ...patch };
      saveGeneralSettings(next);
      return next;
    });
    notify("Preferences saved");
  };

  // MCP handlers
  const toggleMcpServer = (id: string) => {
    setMcpServers((prev) => {
      const next = prev.map((s) => (s.id === id ? { ...s, enabled: !s.enabled } : s));
      saveMcpServers(next);
      return next;
    });
    notify("MCP server updated");
  };

  const deleteMcpServer = (id: string) => {
    setMcpServers((prev) => {
      const next = prev.filter((s) => s.id !== id);
      saveMcpServers(next);
      return next;
    });
    notify("MCP server removed");
  };

  const handleAddMcp = (e: React.FormEvent) => {
    e.preventDefault();
    if (!newMcpName.trim()) return;
    const id = newMcpName.toLowerCase().replace(/[^a-z0-9_-]/g, "-");
    const args = newMcpArgs.trim() ? newMcpArgs.split(" ").filter(Boolean) : [];
    const newServer: McpServerConfig = {
      id,
      name: newMcpName.trim(),
      transport: newMcpTransport,
      command: newMcpCommand.trim() || "npx",
      args,
      description: newMcpDesc.trim() || undefined,
      enabled: true,
    };
    setMcpServers((prev) => {
      const next = [...prev, newServer];
      saveMcpServers(next);
      return next;
    });
    setNewMcpName("");
    setNewMcpArgs("");
    setNewMcpDesc("");
    setShowAddMcp(false);
    notify(`Added MCP server ${newServer.name}`);
  };

  const copyMcpConfig = async () => {
    const snippet = generateClientMcpSnippet(selectedClient, mcpServers);
    try {
      await navigator.clipboard.writeText(snippet);
      setCopiedMcp(true);
      window.setTimeout(() => setCopiedMcp(false), 2000);
      notify(`Copied ${selectedClient} configuration`);
    } catch {
      notify("Failed to copy");
    }
  };

  // Updates handlers
  const checkUpdates = async (channel: UpdateChannel = updatePrefs.channel) => {
    setUpdateStatus("checking");
    try {
      const release = await fetchReleases(channel);
      setLatestRelease(release);
      if (!release) {
        setUpdateStatus("error");
        return;
      }
      // Compare real versions in every channel. A beta preference must not
      // claim an update exists when the newest tag is the one you already run.
      setUpdateStatus(compareSemver(serverVersion, release.version) > 0 ? "available" : "up-to-date");
      const updatedPrefs = { ...updatePrefs, channel, lastChecked: Date.now() };
      setUpdatePrefs(updatedPrefs);
      saveUpdatePreferences(updatedPrefs);
    } catch {
      setUpdateStatus("error");
    }
  };

  /**
   * Start a real download instead of pretending to.
   *
   * Bark cannot install a macOS app in place without the signed updater, so the
   * button opens the release asset (or the release page) and the pane explains
   * what happens next. No progress bar, no fake "ready to apply".
   */
  const downloadUpdate = async () => {
    if (!latestRelease) return;
    const asset =
      latestRelease.assets.find((item) => item.platform === "macos") || latestRelease.assets[0];
    const url = asset?.downloadUrl || latestRelease.htmlUrl;
    const opened = await openExternalUrl(url);
    notify(
      opened
        ? `Opening ${asset?.name || latestRelease.tag} download`
        : "Could not open the download link"
    );
  };

  const copyCliInstall = async () => {
    const cmd = "curl -fsSL https://raw.githubusercontent.com/AkshatNaruka/barkcli/master/install.sh | sh";
    try {
      await navigator.clipboard.writeText(cmd);
      setCopiedCliInstall(true);
      setTimeout(() => setCopiedCliInstall(false), 2000);
      notify("Copied install command");
    } catch {
      notify("Failed to copy");
    }
  };

  // API Keys handlers
  const updateApiKey = (field: keyof ApiKeySettings, val: string) => {
    setApiKeys((prev) => {
      const next = { ...prev, [field]: val };
      saveApiKeySettings(next);
      return next;
    });
  };

  const testOllama = async () => {
    setOllamaTesting(true);
    setOllamaStatus(null);
    try {
      // Probed through the server: a browser page cannot reach
      // 127.0.0.1:11434 directly under CORS, and this way the check uses the
      // same endpoint the agent will actually call.
      const result = await probeOllama(apiKeys.ollamaEndpoint);
      if (!result) {
        setOllamaStatus("Could not reach the local server to run the check.");
        return;
      }
      if (result.ok) {
        const names = result.models.slice(0, 4).join(", ");
        setOllamaStatus(
          result.count > 0
            ? `Connected — ${result.count} model${result.count === 1 ? "" : "s"} (${names}${result.count > 4 ? ", …" : ""})`
            : "Connected, but no models are installed yet. Run: ollama pull llama3.2"
        );
      } else {
        setOllamaStatus(
          `${result.error || "Ollama did not respond"} — start it with: ollama serve`
        );
      }
    } finally {
      setOllamaTesting(false);
    }
  };

  // Terminal handlers
  const updateTerminalSetting = (patch: Partial<TerminalSettings>) => {
    setTerminal((prev) => {
      const next = { ...prev, ...patch };
      saveTerminalSettings(next);
      return next;
    });
    notify("Terminal settings saved");
  };

  const addEnvVar = () => {
    if (!newEnvKey.trim()) return;
    const key = newEnvKey.trim().toUpperCase().replace(/[^A-Z0-9_]/g, "_");
    const value = newEnvVal.trim();
    setTerminal((prev) => {
      const next = { ...prev, envVars: [...prev.envVars.filter((e) => e.key !== key), { key, value }] };
      saveTerminalSettings(next);
      return next;
    });
    setNewEnvKey("");
    setNewEnvVal("");
    notify(`Added environment variable ${key}`);
  };

  const removeEnvVar = (key: string) => {
    setTerminal((prev) => {
      const next = { ...prev, envVars: prev.envVars.filter((e) => e.key !== key) };
      saveTerminalSettings(next);
      return next;
    });
    notify(`Removed ${key}`);
  };

  const currentSection = SECTIONS.find((item) => item.id === section) || SECTIONS[0];

  const renderSidebarContent = (inDrawer: boolean) => (
    <>
      {/* Sidebar Header */}
      <div className="h-12 px-4 flex items-center justify-between border-b border-border shrink-0 bg-surface/30">
        <div className="flex items-center gap-2.5">
          <div className="w-6 h-6 rounded-md bg-accent/15 text-accent-text flex items-center justify-center">
            <Icon name="gear" size={14} />
          </div>
          <span className="text-[13px] font-semibold tracking-tight text-text">Settings</span>
        </div>
        {inDrawer ? (
          <button
            type="button"
            onClick={() => setNavDrawerOpen(false)}
            className="bark-icon-button"
            aria-label="Close settings sections"
            title="Close (Esc)"
          >
            <Icon name="x" size={15} />
          </button>
        ) : (
          <kbd className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-surface border border-border text-muted">
            ⌘,
          </kbd>
        )}
      </div>

      {/* Live Search */}
      <div className="p-3 border-b border-border/60 shrink-0">
        <div className="relative">
          <Icon
            name="search"
            size={13}
            className="absolute left-2.5 top-1/2 -translate-y-1/2 text-muted pointer-events-none"
          />
          <input
            type="text"
            placeholder="Search settings..."
            aria-label="Search settings"
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
            className="w-full pl-8 pr-7 py-1.5 text-xs bg-bg border border-border rounded-lg text-text placeholder:text-muted-subtle focus:outline-none focus:border-border-strong focus:ring-1 focus:ring-accent/30 transition-all"
          />
          {searchQuery ? (
            <button
              type="button"
              onClick={() => setSearchQuery("")}
              className="absolute right-2 top-1/2 -translate-y-1/2 text-muted hover:text-text p-0.5"
              title="Clear"
              aria-label="Clear search"
            >
              <Icon name="x" size={12} />
            </button>
          ) : (
            <kbd className="absolute right-2 top-1/2 -translate-y-1/2 text-[9px] text-muted-subtle font-mono px-1 py-0.2 rounded border border-border/60">
              /
            </kbd>
          )}
        </div>
      </div>

      {/* Navigation list */}
      <nav
        id={inDrawer ? "settings-sections-drawer" : undefined}
        className="settings-nav flex-1 min-h-0 overflow-y-auto p-2 space-y-4"
        aria-label="Settings sections"
      >
        {SECTION_GROUPS.map((group) => {
          const groupItems = group.ids
            .map((id) => SECTIONS.find((s) => s.id === id)!)
            .filter(Boolean)
            .filter((item) => (item.id === "project" ? Boolean(board) : true))
            .filter((item) => {
              if (!searchQuery.trim()) return true;
              const q = searchQuery.toLowerCase();
              return item.label.toLowerCase().includes(q) || item.hint.toLowerCase().includes(q);
            });

          if (groupItems.length === 0) return null;

          return (
            <div key={group.name} className="space-y-0.5">
              <div className="px-2.5 py-1 text-[10px] font-semibold text-muted-subtle uppercase tracking-wider">
                {group.name}
              </div>
              {groupItems.map((item) => {
                const active = section === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    aria-current={active ? "page" : undefined}
                    onClick={() => {
                      setSection(item.id);
                      if (inDrawer) setNavDrawerOpen(false);
                    }}
                    className={`group flex items-start gap-2.5 w-full px-2.5 py-2 rounded-lg text-left transition-colors ${
                      active
                        ? "bg-white/[0.08] text-text shadow-sm"
                        : "text-muted hover:text-text hover:bg-white/[0.04]"
                    }`}
                  >
                    <div
                      className={`mt-0.5 shrink-0 transition-colors ${
                        active ? "text-accent-text" : "text-muted group-hover:text-text"
                      }`}
                    >
                      <Icon name={item.icon} size={15} />
                    </div>
                    <span className="min-w-0 flex-1">
                      <strong
                        className={`block text-[12.5px] leading-tight font-medium ${
                          active ? "text-text" : "text-text/85"
                        }`}
                      >
                        {item.label}
                      </strong>
                      <small className="block mt-0.5 text-[10.5px] leading-tight text-muted truncate">
                        {item.hint}
                      </small>
                    </span>
                  </button>
                );
              })}
            </div>
          );
        })}
      </nav>

      {/* Sidebar Footer */}
      <div
        className="h-10 px-3.5 border-t border-border flex items-center justify-between text-[11px] text-muted shrink-0 bg-surface/30 cursor-default"
        title="Bark by Akshat Naruka (@probiex007) · MIT License"
      >
        <span className="flex items-center gap-1.5 font-medium">
          <span className="w-1.5 h-1.5 rounded-full bg-emerald-500" />
          v{serverVersion}
        </span>
        <span className="font-mono text-[10px] text-muted-subtle">
          {serverBuild ? serverBuild.slice(0, 7) : "local build"}
        </span>
      </div>
    </>
  );

  return (
    <div className="settings-shell flex h-full w-full min-h-0 overflow-hidden bg-bg text-text">
      {/* Left Sidebar (desktop >= 768px) */}
      {!isNarrow && (
        <aside className="w-64 shrink-0 border-r border-border bg-surface/95 flex flex-col h-full min-h-0 select-none">
          {renderSidebarContent(false)}
        </aside>
      )}

      {/* Slide-over drawer (narrow < 768px) */}
      {isNarrow && navDrawerOpen && (
        <AccessibleDialog
          label="Settings sections"
          onClose={() => setNavDrawerOpen(false)}
          scrimClassName="bark-drawer-scrim"
          className="bark-drawer-left"
        >
          <div className="flex flex-col h-full min-h-0 bg-card select-none">
            {renderSidebarContent(true)}
          </div>
        </AccessibleDialog>
      )}

      {/* Right Content Area */}
      <div className="flex-1 min-h-0 min-w-0 flex flex-col h-full bg-bg">
        {/* Top Header Bar */}
        <header className="min-h-12 border-b border-border flex flex-wrap items-center justify-between gap-2 px-3 md:px-6 py-2 shrink-0 bg-surface/30 backdrop-blur-sm pr-12 md:pr-14">
          <div className="flex items-center gap-2 min-w-0">
            {isNarrow && (
              <button
                type="button"
                onClick={() => setNavDrawerOpen((open) => !open)}
                aria-expanded={navDrawerOpen}
                aria-controls="settings-sections-drawer"
                aria-label="Settings sections"
                className="inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-border bg-surface px-2.5 text-xs font-medium text-text hover:bg-card transition-colors cursor-pointer focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-accent"
              >
                <Icon name="menu" size={14} />
                <span>Settings sections</span>
              </button>
            )}
            <nav aria-label="Breadcrumb" className="flex items-center gap-1.5 sm:gap-2 text-xs min-w-0">
              <span className="hidden sm:inline text-muted">Settings</span>
              <span className="hidden sm:inline text-muted-subtle font-mono">/</span>
              <span className="text-text font-semibold truncate">{currentSection?.label}</span>
              {board && currentSection?.id === "project" && (
                <>
                  <span className="hidden sm:inline text-muted-subtle font-mono">/</span>
                  <span className="hidden sm:inline text-muted truncate max-w-[160px]">{board.title}</span>
                </>
              )}
            </nav>
          </div>
          {savedMsg && (
            <div
              className="flex items-center gap-1.5 text-[11px] text-success font-medium bg-success-soft px-2.5 py-1 rounded-md"
              role="status"
            >
              <Icon name="check" size={12} />
              <span>{savedMsg}</span>
            </div>
          )}
        </header>

        {/* Scrollable Content */}
        <div className="settings-content flex-1 min-h-0 overflow-y-auto px-4 py-4 md:px-8 md:py-6">
          <div className="max-w-3xl w-full mx-auto pb-16">
            <div className="settings-content-head mb-6">
              <h2 className="text-xl font-bold tracking-tight text-text">
                {currentSection?.label}
              </h2>
              <p className="mt-1 text-xs text-muted leading-relaxed">
                {currentSection?.hint}
              </p>
            </div>


        {/* 1. Projects Section */}
        {section === "projects" && <ProjectsSettings />}

        {/* Agent worktrees: inventory, merged/stale cleanup */}
        {section === "worktrees" && <WorktreesSettings />}

        {/* 2. General Section */}
        {section === "general" && (
          <>
            <Section
              title="Default Code Editor"
              description="Preferred application for opening project workspaces, files, and unified git diffs."
            >
              <div className="settings-fields">
                <label>
                  <span>Editor</span>
                  <select
                    value={general.defaultEditor}
                    onChange={(e) => updateGeneral({ defaultEditor: e.target.value as any })}
                    className="bark-select"
                  >
                    <option value="vscode">Visual Studio Code (code)</option>
                    <option value="cursor">Cursor (cursor)</option>
                    <option value="rider">JetBrains Rider (rider)</option>
                    <option value="sublime">Sublime Text (subl)</option>
                    <option value="terminal">System Terminal</option>
                    <option value="finder">macOS Finder</option>
                  </select>
                </label>
              </div>
            </Section>

            <Section
              title="Notifications"
              description="Configure system alerts for long-running autonomous intents and background agent tasks."
            >
              <div className="space-y-3 pt-1">
                <label className="flex items-center gap-3 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={general.notifications}
                    onChange={(e) => updateGeneral({ notifications: e.target.checked })}
                    className="rounded border-border accent-accent"
                  />
                  <div>
                    <strong className="text-xs font-medium text-text block">Agent Task Alerts</strong>
                    <span className="text-[11px] text-muted block">
                      Send a system notification when an agent finishes, fails, or asks a question while Bark is in the background.
                    </span>
                  </div>
                </label>

                <label className="flex items-center gap-3 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={general.autoSave}
                    onChange={(e) => updateGeneral({ autoSave: e.target.checked })}
                    className="rounded border-border accent-accent"
                  />
                  <div>
                    <strong className="text-xs font-medium text-text block">Keep unsent prompts</strong>
                    <span className="text-[11px] text-muted block">
                      Restore a half-written prompt when you switch threads or restart Bark. Turn this off to start every composer empty.
                    </span>
                  </div>
                </label>
              </div>
            </Section>

            <Section
              title="Local-First Privacy Architecture"
              description="Bark is designed to run entirely on your local machine with strict zero-telemetry."
            >
              <div className="rounded-lg border border-border/80 bg-white/[0.02] p-3 space-y-2 text-xs">
                <div className="flex items-center gap-2 text-text font-medium">
                  <Icon name="check" size={14} className="text-emerald-400" />
                  <span>Strict Local-First Execution</span>
                </div>
                <p className="text-muted leading-relaxed text-[11px]">
                  All git worktrees, task files, agent sessions, and database states reside solely on this machine.
                  Bark never transmits source code, prompts, or workspace contents to external telemetry collectors.
                </p>
              </div>
            </Section>
          </>
        )}

        {/* 3. Appearance Section */}
        {section === "appearance" && (
          <>
            <Section
              title="Color Theme"
              description="The base palette sets canvas contrast, surface elevation, and typography."
            >
              <div className="grid grid-cols-2 sm:grid-cols-3 gap-2.5 pt-1">
                {THEMES.map((t) => {
                  const active = theme === t.id;
                  return (
                    <button
                      key={t.id}
                      type="button"
                      onClick={() => setTheme(t.id)}
                      className={`flex flex-col gap-1.5 p-3 rounded-lg border text-left transition-all ${
                        active
                          ? "border-accent bg-accent/10 ring-1 ring-accent"
                          : "border-border hover:border-border-strong hover:bg-white/[0.02]"
                      }`}
                    >
                      <div className="flex items-center justify-between">
                        <strong className="text-xs font-medium text-text">{t.label}</strong>
                        {active && <Icon name="check" size={13} className="text-accent" />}
                      </div>
                      <span className="text-[11px] text-muted leading-tight">{t.hint}</span>
                    </button>
                  );
                })}
              </div>
            </Section>

            <Section
              title="Accent Color"
              description="Applied to active states, focus rings, and primary highlights."
            >
              <div className="flex flex-wrap gap-2.5 pt-1">
                {ACCENT_IDS.map((aid) => {
                  const active = app.accent === aid;
                  const color = accentColor(aid, app.theme === "light" ? "light" : "dark");
                  return (
                    <button
                      key={aid}
                      type="button"
                      onClick={() => app.setAccent(aid)}
                      className={`flex items-center gap-2 px-3 py-1.5 rounded-full border text-xs transition-all ${
                        active
                          ? "border-accent bg-white/[0.08] ring-1 ring-accent text-text"
                          : "border-border/70 text-muted hover:text-text hover:bg-white/[0.03]"
                      }`}
                    >
                      <span
                        className="w-3 h-3 rounded-full shrink-0"
                        style={{ backgroundColor: color }}
                      />
                      <span>{accentLabel(aid)}</span>
                    </button>
                  );
                })}
              </div>
            </Section>

            <Section
              title="Activity Rail Style"
              description="Choose between a compact icon rail or icons with navigation text labels."
            >
              <div className="flex items-center gap-3 pt-1">
                <button
                  type="button"
                  onClick={() => app.setRailStyle("icons")}
                  className={`px-3 py-1.5 rounded-lg border text-xs font-medium transition-all ${
                    app.railStyle === "icons"
                      ? "border-accent bg-accent/10 text-text"
                      : "border-border text-muted hover:text-text"
                  }`}
                >
                  Icons only
                </button>
                <button
                  type="button"
                  onClick={() => app.setRailStyle("labels")}
                  className={`px-3 py-1.5 rounded-lg border text-xs font-medium transition-all ${
                    app.railStyle === "labels"
                      ? "border-accent bg-accent/10 text-text"
                      : "border-border text-muted hover:text-text"
                  }`}
                >
                  Icons + Labels
                </button>
              </div>
            </Section>

            <Section
              title="Left navigation"
              description="Every destination lives on the left rail — there is no top navigation. Reorder them here (⌘1…9 follow this order) and hide the ones you never open."
            >
              <div className="rounded-lg border border-border/70 divide-y divide-border/60 overflow-hidden">
                {app.railOrder.map((id) => {
                  const def = SURFACES.find((s) => s.id === id);
                  if (!def) return null;
                  const isHidden = app.hidden.includes(id);
                  const pos = visibleRail.indexOf(id);
                  return (
                    <div
                      key={id}
                      className={`flex items-center gap-2.5 px-3 py-2 transition-colors ${
                        isHidden ? "opacity-55" : "hover:bg-white/[0.02]"
                      }`}
                    >
                      <Icon
                        name={def.icon}
                        size={14}
                        className={isHidden ? "text-muted" : "text-accent"}
                      />
                      <div className="min-w-0 flex-1">
                        <div className={`text-xs font-medium ${isHidden ? "text-muted" : "text-text"}`}>
                          {def.label}
                        </div>
                        <div className="truncate text-[10.5px] text-muted">{def.hint}</div>
                      </div>
                      <span
                        className={`rounded px-1.5 py-0.5 text-[10px] font-mono ${
                          isHidden ? "text-muted-subtle" : "bg-white/[0.06] text-muted-strong"
                        }`}
                      >
                        {isHidden ? "Hidden" : pos + 1}
                      </span>
                      <div className="flex items-center gap-0.5">
                        <button
                          type="button"
                          onClick={() => app.moveSurface(id, -1)}
                          disabled={isHidden || pos <= 0}
                          className="flex h-6 w-6 items-center justify-center rounded text-muted transition-colors hover:bg-white/[0.06] hover:text-text disabled:opacity-20"
                          title="Move up"
                          aria-label={`Move ${def.label} up`}
                        >
                          <Icon name="arrowUp" size={11} />
                        </button>
                        <button
                          type="button"
                          onClick={() => app.moveSurface(id, 1)}
                          disabled={isHidden || pos < 0 || pos >= visibleRail.length - 1}
                          className="flex h-6 w-6 items-center justify-center rounded text-muted transition-colors hover:bg-white/[0.06] hover:text-text disabled:opacity-20"
                          title="Move down"
                          aria-label={`Move ${def.label} down`}
                        >
                          <Icon name="arrowDown" size={11} />
                        </button>
                        <button
                          type="button"
                          onClick={() => app.toggleSurface(id)}
                          className="flex h-6 w-6 items-center justify-center rounded text-muted transition-colors hover:bg-white/[0.06] hover:text-text"
                          title={isHidden ? "Show on the rail" : "Hide from the rail"}
                          aria-label={`${isHidden ? "Show" : "Hide"} ${def.label}`}
                          aria-pressed={!isHidden}
                        >
                          <Icon name={isHidden ? "eyeOff" : "eye"} size={13} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
              <p className="mt-2 text-[10.5px] text-muted-subtle">
                At least one destination always stays on the rail. Docs, Search, Usage and Settings
                live in the rail footer and stay put.
              </p>
            </Section>

            <Section
              title="Share this look"
              description="Theme, accent, rail style, and this navigation order travel together in one link."
            >
              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button
                  type="button"
                  onClick={() =>
                    void copyText(shareUrl(appearanceNow))
                      .then(() => flashAppearance("Link copied"))
                      .catch(() => flashAppearance("Copy failed"))
                  }
                  className="flex items-center gap-1.5 rounded-lg border border-border px-3 py-1.5 text-xs text-text transition-colors hover:border-border-strong hover:bg-white/[0.03]"
                >
                  <Icon name="link" size={12} /> Copy link
                </button>
                <button
                  type="button"
                  onClick={() =>
                    void copyText(JSON.stringify(appearanceNow, null, 2))
                      .then(() => flashAppearance("JSON copied"))
                      .catch(() => flashAppearance("Copy failed"))
                  }
                  className="flex items-center gap-1.5 rounded-lg border border-border px-3 py-1.5 text-xs text-text transition-colors hover:border-border-strong hover:bg-white/[0.03]"
                >
                  <Icon name="copy" size={12} /> Copy JSON
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setAppearanceImportOpen((open) => !open);
                    setAppearanceImportError(null);
                  }}
                  className="flex items-center gap-1.5 rounded-lg border border-border px-3 py-1.5 text-xs text-text transition-colors hover:border-border-strong hover:bg-white/[0.03]"
                >
                  <Icon name="download" size={12} /> Import a preset
                </button>
                {appearanceCopied && (
                  <span className="text-[11px] text-success">{appearanceCopied}</span>
                )}
              </div>

              {appearanceImportOpen && (
                <div className="mt-2.5">
                  <textarea
                    value={appearanceImport}
                    onChange={(event) => {
                      setAppearanceImport(event.target.value);
                      setAppearanceImportError(null);
                    }}
                    rows={3}
                    spellCheck={false}
                    placeholder="Paste a Bark preset link or JSON"
                    aria-label="Appearance preset"
                    className="w-full resize-y rounded-lg border border-border bg-bg px-3 py-2 font-mono text-[11px] text-text placeholder:text-muted-subtle focus:border-accent focus:outline-none"
                  />
                  {appearanceImportError && (
                    <p className="mt-1.5 text-[11px] text-danger">{appearanceImportError}</p>
                  )}
                  <div className="mt-1.5 flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => {
                        const parsed = parseAppearance(appearanceImport);
                        if (!parsed) {
                          setAppearanceImportError("That doesn't look like a Bark preset.");
                          return;
                        }
                        app.setAppearance(parsed);
                        setAppearanceImport("");
                        setAppearanceImportOpen(false);
                        flashAppearance("Preset applied");
                      }}
                      className="bark-button cursor-pointer"
                    >
                      Apply preset
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setAppearanceImportOpen(false);
                        setAppearanceImportError(null);
                      }}
                      className="text-[11px] text-muted transition-colors hover:text-text"
                    >
                      Cancel
                    </button>
                  </div>
                </div>
              )}
            </Section>

            <Section
              title="Reset Appearance"
              description="Restore the factory default theme, neutral accent, and rail arrangement."
            >
              <button
                type="button"
                className="bark-button cursor-pointer"
                onClick={() => app.reset()}
              >
                <Icon name="refresh" size={12} />
                Reset to default appearance
              </button>
            </Section>
          </>
        )}

        {/* 4. Agents Section */}
        {section === "agents" && (
          <>
            <Section
              title="Providers"
              description="Connect a coding agent once. Bark verifies it with the local CLI and only offers connected agents in threads."
            >
              {(() => {
                const working = providers.filter(isWorkingProvider);
                const groups = [...providers]
                  .map((provider) => ({ provider, group: providerGroup(provider) }))
                  .sort((a, b) => a.group.order - b.group.order);
                let lastGroup = "";
                return (
                  <>
                    <div className="settings-provider-summary" role="status">
                      <span className="settings-provider-count">
                        <strong>{working.length}</strong> connected
                      </span>
                      <span className="settings-provider-sep">·</span>
                      <span>{providers.length - working.length} need setup</span>
                      {waitingId && (
                        <span className="settings-provider-waiting">
                          <Icon name="refresh" size={11} className="animate-spin" />
                          Waiting for sign-in…
                        </span>
                      )}
                    </div>
                    <div className="settings-agents">
                      {providers.length === 0 && !providersBusy ? (
                        <p className="settings-empty">
                          No local agents reported by the server. Open project setup to check
                          the CLI installation.
                        </p>
                      ) : providers.length === 0 ? (
                        <p className="settings-empty">Checking installed agents…</p>
                      ) : (
                        groups.map(({ provider, group }) => {
                          const state = providerState(provider);
                          const connected = isWorkingProvider(provider);
                          const waiting = waitingId === provider.id;
                          const heading = group.key !== lastGroup ? group.label : null;
                          lastGroup = group.key;
                          return (
                            <React.Fragment key={provider.id}>
                              {heading && <div className="settings-agent-group">{heading}</div>}
                              <div className={`settings-agent ${connected ? "is-connected" : ""}`}>
                                <ProviderIcon id={provider.id} name={provider.name} size={20} />
                                <div className="settings-agent-copy">
                                  <strong>{provider.name}</strong>
                                  <small>
                                    {provider.command}
                                    {provider.version ? ` · ${provider.version}` : ""}
                                    {provider.available
                                      ? provider.auth_source === "env"
                                        ? " · API key from Settings"
                                        : provider.auth_source === "cli" && connected
                                          ? " · signed in locally"
                                          : ""
                                      : ""}
                                  </small>
                                </div>
                                <span className={`settings-status is-${state.tone}`}>{state.label}</span>
                                {connected ? (
                                  <span className="settings-agent-inline">In thread pickers</span>
                                ) : null}
                                {!connected && provider.available && waiting ? (
                                  <button
                                    type="button"
                                    className="bark-button"
                                    onClick={stopWaiting}
                                    title="Stop checking for sign-in"
                                  >
                                    Stop waiting
                                  </button>
                                ) : null}
                                {!connected && provider.available && !waiting && provider.auth_command ? (
                                  <button
                                    type="button"
                                    className="bark-button"
                                    onClick={() => void authenticate(provider)}
                                    disabled={authBusy !== null}
                                    title={provider.auth_hint}
                                  >
                                    Connect
                                  </button>
                                ) : null}
                                {!connected && provider.available && !waiting ? (
                                  <button
                                    type="button"
                                    className="bark-button"
                                    onClick={() => void verifyProvider(provider)}
                                    disabled={authBusy !== null}
                                    title="Re-check local credentials after signing in"
                                  >
                                    {authBusy === provider.id ? "Checking…" : "Verify"}
                                  </button>
                                ) : null}
                                {!provider.available && provider.auth_source === "none" ? (
                                  <span className="settings-agent-inline is-muted">CLI not found</span>
                                ) : null}
                              </div>
                            </React.Fragment>
                          );
                        })
                      )}
                    </div>
                  </>
                );
              })()}
              <div className="settings-inline-actions">
                <button type="button" className="bark-button" onClick={() => void loadProviders(true)} disabled={providersBusy}>
                  <Icon name="refresh" size={12} className={providersBusy ? "animate-spin" : ""} />
                  {providersBusy ? "Checking…" : "Recheck"}
                </button>
                <button type="button" className="bark-button" onClick={() => setSection("keys")}>
                  API keys
                </button>
                <button
                  type="button"
                  className="bark-button"
                  onClick={() => navigate("operations", { tool: "workspace" })}
                >
                  Project setup
                </button>
              </div>
              {authNote && (
                <p className="settings-note" role="status">
                  {authNote}
                </p>
              )}
            </Section>

            <Section
              title="Agent behavior"
              description="Rules and automations are project tools, not global settings."
            >
              <div className="settings-inline-actions">
                <button type="button" className="bark-button" onClick={() => navigate("operations", { tool: "rules" })}>
                  Rules
                </button>
                <button type="button" className="bark-button" onClick={() => navigate("operations", { tool: "automations" })}>
                  Automations
                </button>
                <button type="button" className="bark-button" onClick={() => navigate("skills")}>
                  Skills
                </button>
              </div>
            </Section>
          </>
        )}

        {/* 5. MCP (Model Context Protocol) Section */}
        {section === "mcp" && (
          <>
            <Section
              title="Bark MCP Server"
              description="Bark runs an in-process JSON-RPC MCP server. AI agents connect via stdio to access project intent, boards, worktrees, and test gates."
            >
              <div className="rounded-xl border border-border bg-white/[0.02] p-3.5 space-y-3">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-2.5">
                    <span className="relative flex h-2.5 w-2.5">
                      <span className="relative inline-flex rounded-full h-2.5 w-2.5 bg-emerald-500" />
                    </span>
                    <strong className="text-xs font-semibold text-text">barkcli-mcp</strong>
                    <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-emerald-500/10 text-emerald-400 border border-emerald-500/20">
                      stdio · on demand
                    </span>
                  </div>
                  <span className="text-[11px] font-mono text-muted">Protocol: 2024-11-05</span>
                </div>

                <div className="flex items-center gap-2 text-xs bg-bg/80 border border-border/60 rounded-lg p-2 font-mono text-muted-strong">
                  <span className="text-accent select-none">$</span>
                  <span>barkcli mcp</span>
                </div>

                <div className="pt-1">
                  <button
                    type="button"
                    onClick={() => setShowToolsList((prev) => !prev)}
                    className="text-xs text-accent hover:underline flex items-center gap-1 font-medium"
                  >
                    <Icon name={showToolsList ? "chevUp" : "chevDown"} size={13} />
                    {showToolsList ? "Hide exposed tools" : `View exposed MCP tools (${BARK_MCP_TOOLS.length})`}
                  </button>

                  {showToolsList && (
                    <div className="mt-2.5 space-y-1.5 border-t border-border/60 pt-2.5">
                      {BARK_MCP_TOOLS.map((tool) => (
                        <div key={tool.name} className="flex items-start justify-between gap-3 text-xs p-1.5 rounded hover:bg-white/[0.02]">
                          <div>
                            <span className="font-mono text-text font-medium">{tool.name}</span>
                            <p className="text-[11px] text-muted mt-0.5">{tool.description}</p>
                          </div>
                          <span className={`text-[10px] px-1.5 py-0.5 rounded font-mono shrink-0 ${tool.readOnly ? "bg-white/[0.04] text-muted" : "bg-accent/15 text-accent"}`}>
                            {tool.readOnly ? "read-only" : "mutation"}
                          </span>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </Section>

            <Section
              title="Client Configuration Generator"
              description="Copy one-click setup snippets into your preferred AI agent environment."
            >
              <div className="space-y-3">
                <div className="flex items-center gap-1.5 border-b border-border/80 pb-2">
                  {(["claude", "cursor", "opencode", "windsurf"] as McpClientType[]).map((c) => (
                    <button
                      key={c}
                      type="button"
                      onClick={() => setSelectedClient(c)}
                      className={`px-3 py-1 rounded-md text-xs font-medium transition-all ${
                        selectedClient === c
                          ? "bg-accent/15 text-accent font-semibold"
                          : "text-muted hover:text-text hover:bg-white/[0.04]"
                      }`}
                    >
                      {c === "claude" ? "Claude Code" : c === "cursor" ? "Cursor" : c === "opencode" ? "OpenCode" : "Windsurf"}
                    </button>
                  ))}
                </div>

                <div className="relative">
                  <pre className="p-3 rounded-lg bg-[#0f0f11] border border-border text-[11px] font-mono text-text overflow-x-auto max-h-48">
                    {generateClientMcpSnippet(selectedClient, mcpServers)}
                  </pre>
                  <button
                    type="button"
                    onClick={copyMcpConfig}
                    className="absolute top-2 right-2 px-2.5 py-1 rounded bg-card border border-border text-xs text-text hover:bg-card-hover flex items-center gap-1 shadow-sm"
                  >
                    <Icon name={copiedMcp ? "check" : "copy"} size={12} className={copiedMcp ? "text-emerald-400" : ""} />
                    {copiedMcp ? "Copied" : "Copy Snippet"}
                  </button>
                </div>
              </div>
            </Section>

            <Section
              title="Configured MCP Servers"
              description="Enabled servers are handed to Claude Code runs automatically. For other agents, copy the generated snippet above."
            >
              <div className="space-y-2">
                {mcpServers.map((server) => (
                  <div
                    key={server.id}
                    className={`flex items-center justify-between p-3 rounded-xl border transition-all ${
                      server.enabled
                        ? "border-border bg-white/[0.02]"
                        : "border-border/40 bg-transparent opacity-60"
                    }`}
                  >
                    <div className="flex items-center gap-3 min-w-0">
                      <input
                        type="checkbox"
                        checked={server.enabled}
                        onChange={() => toggleMcpServer(server.id)}
                        className="rounded border-border accent-accent h-4 w-4 cursor-pointer"
                        title={server.enabled ? "Disable server" : "Enable server"}
                      />
                      <div className="min-w-0">
                        <div className="flex items-center gap-2">
                          <strong className="text-xs font-semibold text-text truncate">{server.name}</strong>
                          <span className="text-[10px] font-mono px-1.5 py-0.2 rounded bg-white/[0.05] text-muted">
                            {server.transport}
                          </span>
                          {server.builtin && (
                            <span className="text-[10px] font-mono px-1.5 py-0.2 rounded bg-accent/15 text-accent">
                              Built-in
                            </span>
                          )}
                        </div>
                        <p className="text-[11px] text-muted truncate mt-0.5">
                          {server.description || `${server.command} ${server.args?.join(" ")}`}
                        </p>
                      </div>
                    </div>

                    {!server.builtin && (
                      <button
                        type="button"
                        onClick={() => deleteMcpServer(server.id)}
                        className="text-muted hover:text-red-400 p-1.5 rounded hover:bg-white/[0.05]"
                        title="Remove server"
                      >
                        <Icon name="trash" size={13} />
                      </button>
                    )}
                  </div>
                ))}
              </div>

              {!showAddMcp ? (
                <div className="pt-2">
                  <button
                    type="button"
                    onClick={() => setShowAddMcp(true)}
                    className="bark-button flex items-center gap-1.5"
                  >
                    <Icon name="plus" size={13} />
                    Add Custom MCP Server
                  </button>
                </div>
              ) : (
                <form onSubmit={handleAddMcp} className="mt-3 p-3.5 rounded-xl border border-border bg-card space-y-3">
                  <h4 className="text-xs font-semibold text-text">Add New MCP Server</h4>
                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-3 text-xs">
                    <label className="space-y-1">
                      <span className="text-muted">Server Name</span>
                      <input
                        value={newMcpName}
                        onChange={(e) => setNewMcpName(e.target.value)}
                        placeholder="e.g. Postgres DB"
                        required
                        className="bark-input w-full"
                      />
                    </label>
                    <label className="space-y-1">
                      <span className="text-muted">Transport</span>
                      <select
                        value={newMcpTransport}
                        onChange={(e) => setNewMcpTransport(e.target.value as any)}
                        className="bark-select w-full"
                      >
                        <option value="stdio">stdio (Local Command)</option>
                        <option value="sse">SSE (HTTP Server-Sent Events)</option>
                      </select>
                    </label>
                    <label className="space-y-1">
                      <span className="text-muted">Command / Executable</span>
                      <input
                        value={newMcpCommand}
                        onChange={(e) => setNewMcpCommand(e.target.value)}
                        placeholder="e.g. npx"
                        required
                        className="bark-input w-full"
                      />
                    </label>
                    <label className="space-y-1">
                      <span className="text-muted">Arguments</span>
                      <input
                        value={newMcpArgs}
                        onChange={(e) => setNewMcpArgs(e.target.value)}
                        placeholder="-y @modelcontextprotocol/server-postgres postgresql://..."
                        className="bark-input w-full"
                      />
                    </label>
                  </div>
                  <label className="space-y-1 block text-xs">
                    <span className="text-muted">Description (optional)</span>
                    <input
                      value={newMcpDesc}
                      onChange={(e) => setNewMcpDesc(e.target.value)}
                      placeholder="Brief note on what capabilities this provides"
                      className="bark-input w-full"
                    />
                  </label>
                  <div className="flex items-center gap-2 pt-1">
                    <button type="submit" className="bark-primary text-xs">
                      Save MCP Server
                    </button>
                    <button type="button" onClick={() => setShowAddMcp(false)} className="bark-button text-xs">
                      Cancel
                    </button>
                  </div>
                </form>
              )}
            </Section>
          </>
        )}

        {/* 6. API Keys Section */}
        {section === "keys" && (
          <>
            <Section
              title="Cloud Model Providers"
              description="Stored on this machine in the macOS Keychain when available (otherwise ~/.bark/settings.json, mode 0600) and passed to agents as their standard environment variables."
            >
              <div className="space-y-3">
                {[
                  { id: "anthropicKey", label: "Anthropic API Key", hint: "sk-ant-...", placeholder: "sk-ant-api03-..." },
                  { id: "openaiKey", label: "OpenAI API Key", hint: "sk-proj-...", placeholder: "sk-proj-..." },
                  { id: "geminiKey", label: "Google Gemini API Key", hint: "AIzaSy...", placeholder: "AIzaSy..." },
                  { id: "openrouterKey", label: "OpenRouter API Key", hint: "sk-or-...", placeholder: "sk-or-v1-..." },
                ].map(({ id, label, hint, placeholder }) => {
                  const val = (apiKeys as any)[id] || "";
                  const visible = Boolean(showKey[id]);
                  return (
                    <div key={id} className="p-3 rounded-lg border border-border bg-white/[0.02] space-y-1.5">
                      <div className="flex items-center justify-between text-xs">
                        <strong className="text-text font-medium">{label}</strong>
                        <span className={`text-[10px] font-mono px-1.5 py-0.5 rounded ${val ? "bg-emerald-500/10 text-emerald-400" : "bg-white/[0.05] text-muted"}`}>
                          {val ? "Configured" : "Not Set"}
                        </span>
                      </div>
                      <div className="flex items-center gap-2">
                        <input
                          type={visible ? "text" : "password"}
                          value={val}
                          onChange={(e) => updateApiKey(id as any, e.target.value)}
                          placeholder={placeholder}
                          className="bark-input flex-1 font-mono text-xs"
                        />
                        <button
                          type="button"
                          onClick={() => setShowKey((prev) => ({ ...prev, [id]: !visible }))}
                          className="bark-button text-xs px-2.5 py-1.5"
                          title={visible ? "Hide key" : "Reveal key"}
                        >
                          <Icon name={visible ? "eyeOff" : "eye"} size={13} />
                        </button>
                      </div>
                    </div>
                  );
                })}
              </div>
            </Section>

            <Section
              title="Local Models & Ollama"
              description="Run local open-weight models (Llama, DeepSeek, Qwen) completely offline."
            >
              <div className="p-3.5 rounded-xl border border-border bg-white/[0.02] space-y-3">
                <div className="space-y-1 text-xs">
                  <span className="text-muted block">Ollama Base Endpoint</span>
                  <div className="flex items-center gap-2">
                    <input
                      value={apiKeys.ollamaEndpoint}
                      onChange={(e) => updateApiKey("ollamaEndpoint", e.target.value)}
                      placeholder="http://127.0.0.1:11434"
                      className="bark-input flex-1 font-mono text-xs"
                    />
                    <button
                      type="button"
                      onClick={testOllama}
                      disabled={ollamaTesting}
                      className="bark-button text-xs shrink-0"
                    >
                      <Icon name="refresh" size={12} className={ollamaTesting ? "animate-spin" : ""} />
                      {ollamaTesting ? "Testing…" : "Test Connection"}
                    </button>
                  </div>
                </div>

                {ollamaStatus && (
                  <p className="text-[11px] font-mono text-text bg-card p-2 rounded border border-border/80">
                    {ollamaStatus}
                  </p>
                )}
              </div>
            </Section>

            <Section
              title="Default agent & model"
              description="Pre-selected for new conversations. Every thread can still switch agent from its composer."
            >
              <div className="settings-fields">
                <label>
                  <span>Agent</span>
                  <select
                    value={apiKeys.defaultBackend}
                    onChange={(e) => updateApiKey("defaultBackend", e.target.value)}
                    className="bark-select"
                  >
                    <option value="">Ask me in each new thread</option>
                    {providers.filter(isWorkingProvider).map((provider) => (
                      <option key={provider.id} value={provider.id}>
                        {provider.name}
                      </option>
                    ))}
                    {apiKeys.defaultBackend && !providers.some((provider) => provider.id === apiKeys.defaultBackend && isWorkingProvider(provider)) ? (
                      <option value={apiKeys.defaultBackend} disabled>
                        {apiKeys.defaultBackend} (not connected)
                      </option>
                    ) : null}
                  </select>
                </label>
                <label>
                  <span>Model</span>
                  <select
                    value={apiKeys.defaultModel}
                    onChange={(e) => updateApiKey("defaultModel", e.target.value)}
                    className="bark-select"
                    disabled={!apiKeys.defaultBackend}
                  >
                    <option value="">Agent default</option>
                    {defaultModels.map((model) => (
                      <option key={model} value={model}>{model}</option>
                    ))}
                  </select>
                </label>
              </div>
              <p className="settings-note">
                {providers.some(isWorkingProvider)
                  ? "Models come from the selected agent, not a hardcoded list. Credentials for cloud providers are injected into the agent's environment from this page."
                  : "Connect a provider first. Only verified agents can be chosen as the default."}
              </p>
              <div className="flex items-center justify-between pt-2 border-t border-border/30">
                <span className="text-[11px] text-muted">
                  {modelSyncReport ? `${modelSyncReport.totalModels} models live synced across ${modelSyncReport.providers.length} providers` : "Live market sync active"}
                </span>
                <button
                  type="button"
                  onClick={() => void handleSyncModels()}
                  disabled={isSyncingModels}
                  className="text-xs text-accent hover:underline flex items-center gap-1 font-medium"
                >
                  <Icon name="refresh" size={11} className={isSyncingModels ? "animate-spin" : ""} />
                  {isSyncingModels ? "Syncing models…" : "Sync models now"}
                </button>
              </div>
            </Section>
          </>
        )}

        {/* 7. Terminal Section */}
        {section === "terminal" && (
          <>
            <Section
              title="Shell Environment"
              description="Executable binary used for background operations, task commands, and interactive drawers."
            >
              <div className="settings-fields">
                <label>
                  <span>Shell Path</span>
                  <select
                    value={terminal.shell}
                    onChange={(e) => updateTerminalSetting({ shell: e.target.value })}
                    className="bark-select"
                  >
                    <option value="/bin/zsh">Zsh (/bin/zsh)</option>
                    <option value="/bin/bash">Bash (/bin/bash)</option>
                    <option value="/bin/fish">Fish (/bin/fish)</option>
                    <option value="/bin/sh">POSIX Shell (/bin/sh)</option>
                  </select>
                </label>
              </div>
            </Section>

            <Section
              title="Typography & Appearance"
              description="Customize the monospace font, scale, and cursor for code and console output."
            >
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-3 text-xs pt-1">
                <label className="space-y-1">
                  <span className="text-muted">Font Family</span>
                  <select
                    value={terminal.fontFamily}
                    onChange={(e) => updateTerminalSetting({ fontFamily: e.target.value })}
                    className="bark-select w-full"
                  >
                    <option value="JetBrains Mono">JetBrains Mono</option>
                    <option value="Fira Code">Fira Code</option>
                    <option value="SF Mono">SF Mono</option>
                    <option value="Menlo">Menlo</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span className="text-muted">Font Size</span>
                  <select
                    value={terminal.fontSize}
                    onChange={(e) => updateTerminalSetting({ fontSize: parseInt(e.target.value, 10) })}
                    className="bark-select w-full"
                  >
                    {[11, 12, 13, 14, 15, 16].map((s) => (
                      <option key={s} value={s}>{s}px</option>
                    ))}
                  </select>
                </label>

                <label className="space-y-1">
                  <span className="text-muted">Cursor Style</span>
                  <select
                    value={terminal.cursorStyle}
                    onChange={(e) => updateTerminalSetting({ cursorStyle: e.target.value as any })}
                    className="bark-select w-full"
                  >
                    <option value="block">Block ( █ )</option>
                    <option value="bar">Bar ( | )</option>
                    <option value="underline">Underline ( _ )</option>
                  </select>
                </label>

                <label className="space-y-1">
                  <span className="text-muted">Line Height</span>
                  <select
                    value={String(terminal.lineHeight)}
                    onChange={(e) => updateTerminalSetting({ lineHeight: parseFloat(e.target.value) })}
                    className="bark-select w-full"
                  >
                    {[1.2, 1.35, 1.5, 1.65, 1.8].map((l) => (
                      <option key={l} value={l}>{l.toFixed(2)}</option>
                    ))}
                  </select>
                </label>
              </div>

              <div className="mt-3 p-3 rounded-lg bg-[#0c0c0e] border border-border/80">
                <span className="text-[10px] text-muted-dim font-mono uppercase block mb-1">Terminal Preview</span>
                <div
                  style={{
                    fontFamily: `${terminal.fontFamily}, monospace`,
                    fontSize: `${terminal.fontSize}px`,
                    lineHeight: terminal.lineHeight,
                  }}
                  className="text-text space-y-1"
                >
                  <p><span className="text-emerald-400">~/project</span> on <span className="text-accent">master</span></p>
                  <p className="flex items-center gap-1.5">
                    <span className="text-muted select-none">$</span>
                    <span>cargo test --quiet</span>
                    <span
                      className={`animate-pulse bg-accent inline-block align-middle ${
                        terminal.cursorStyle === "bar"
                          ? "w-px h-4"
                          : terminal.cursorStyle === "underline"
                            ? "w-2 h-px mb-0.5"
                            : "w-2 h-4"
                      }`}
                    />
                  </p>
                </div>
              </div>
            </Section>

            <Section
              title="Custom Environment Variables"
              description="Injected into agent sub-processes and automated test executions."
            >
              <div className="space-y-2">
                {terminal.envVars.map((env) => (
                  <div key={env.key} className="flex items-center justify-between p-2 rounded-lg border border-border bg-white/[0.02] text-xs font-mono">
                    <div className="flex items-center gap-2">
                      <span className="text-accent font-semibold">{env.key}</span>
                      <span className="text-muted">=</span>
                      <span className="text-text">{env.value}</span>
                    </div>
                    <button
                      type="button"
                      onClick={() => removeEnvVar(env.key)}
                      className="text-muted hover:text-red-400 p-1"
                      title="Remove variable"
                    >
                      <Icon name="x" size={13} />
                    </button>
                  </div>
                ))}

                <div className="flex items-center gap-2 pt-1">
                  <input
                    value={newEnvKey}
                    onChange={(e) => setNewEnvKey(e.target.value)}
                    placeholder="KEY (e.g. RUST_LOG)"
                    className="bark-input flex-1 font-mono text-xs uppercase"
                  />
                  <input
                    value={newEnvVal}
                    onChange={(e) => setNewEnvVal(e.target.value)}
                    placeholder="VALUE"
                    className="bark-input flex-1 font-mono text-xs"
                  />
                  <button type="button" onClick={addEnvVar} className="bark-button text-xs shrink-0">
                    <Icon name="plus" size={13} /> Add
                  </button>
                </div>
              </div>
            </Section>
          </>
        )}

        {/* 8. Updates & Auto-Download Section */}
        {section === "updates" && (
          <>
            <Section
              title="Software Version"
              description="Bark checks official release tags on GitHub to ensure your management layer and agent harness are current."
            >
              <div className="rounded-xl border border-border bg-white/[0.02] p-4 space-y-4">
                <div className="flex items-center justify-between">
                  <div>
                    <div className="flex items-center gap-2">
                      <strong className="text-sm font-semibold text-text">Bark v{serverVersion}</strong>
                      <span className="text-[10px] font-mono px-2 py-0.5 rounded bg-white/[0.06] text-muted">
                        {serverBuild ? `git: ${serverBuild.slice(0, 7)}` : "local build"}
                      </span>
                    </div>
                    <p className="text-[11px] text-muted mt-1">
                      Target: {isDesktop() ? "macOS Desktop Shell (Apple Silicon / aarch64)" : "Browser / CLI Server"}
                    </p>
                  </div>

                  <div>
                    {updateStatus === "up-to-date" && (
                      <span className="flex items-center gap-1.5 text-xs text-emerald-400 font-medium bg-emerald-500/10 px-2.5 py-1 rounded-full border border-emerald-500/20">
                        <Icon name="check" size={13} /> Up to date
                      </span>
                    )}
                    {updateStatus === "available" && (
                      <span className="flex items-center gap-1.5 text-xs text-amber-400 font-medium bg-amber-500/10 px-2.5 py-1 rounded-full border border-amber-500/20">
                        <Icon name="download" size={13} /> Update available
                      </span>
                    )}
                  </div>
                </div>

                <div className="flex items-center gap-3 pt-1">
                  <button
                    type="button"
                    onClick={() => void checkUpdates()}
                    disabled={updateStatus === "checking"}
                    className="bark-button flex items-center gap-1.5 text-xs"
                  >
                    <Icon name="refresh" size={12} className={updateStatus === "checking" ? "animate-spin" : ""} />
                    {updateStatus === "checking" ? "Checking releases…" : "Check for updates"}
                  </button>

                  {updatePrefs.lastChecked && (
                    <span className="text-[11px] text-muted">
                      Last checked: {new Date(updatePrefs.lastChecked).toLocaleTimeString()}
                    </span>
                  )}
                </div>
              </div>
            </Section>

            {/* AI Model Registry & Market Sync */}
            <Section
              title="AI Model Registry & Market Sync"
              description="Automatically detects and synchronizes new models as soon as they launch from Anthropic, OpenAI, OpenCode, Google Gemini, Ollama, and more."
            >
              <div className="rounded-xl border border-border bg-white/[0.02] p-4 space-y-4">
                <div className="flex flex-wrap items-center justify-between gap-3">
                  <div>
                    <div className="flex items-center gap-2">
                      <strong className="text-sm font-semibold text-text">
                        {modelSyncReport ? `${modelSyncReport.totalModels} AI Models Available` : "AI Model Sync"}
                      </strong>
                      <span className="flex items-center gap-1 text-[11px] font-mono px-2 py-0.5 rounded-full bg-emerald-500/10 text-emerald-400 border border-emerald-500/20">
                        <span className="w-1.5 h-1.5 rounded-full bg-emerald-400 animate-pulse" />
                        Live Sync Active
                      </span>
                    </div>
                    <p className="text-[11px] text-muted mt-1">
                      {modelSyncReport?.syncedAt
                        ? `Last synced: ${new Date(modelSyncReport.syncedAt).toLocaleTimeString()} (${new Date(modelSyncReport.syncedAt).toLocaleDateString()})`
                        : "Synchronized with local CLIs, T3 Code profile bridges, and live provider registries."}
                    </p>
                  </div>

                  <div className="flex items-center gap-2">
                    <button
                      type="button"
                      onClick={() => void handleSyncModels()}
                      disabled={isSyncingModels}
                      className="bark-primary flex items-center gap-1.5 text-xs px-3 py-1.5 shadow-sm"
                    >
                      <Icon name="refresh" size={13} className={isSyncingModels ? "animate-spin" : ""} />
                      {isSyncingModels ? "Syncing models…" : "Sync models now"}
                    </button>
                  </div>
                </div>

                {modelSyncMsg && (
                  <div className="text-xs font-mono text-accent bg-accent/10 px-3 py-2 rounded-lg border border-accent/20 flex items-center gap-2">
                    <Icon name="check" size={13} />
                    <span>{modelSyncMsg}</span>
                  </div>
                )}

                {/* Auto-sync Switch */}
                <div className="pt-2 border-t border-border/40 flex items-center justify-between">
                  <div className="space-y-0.5">
                    <span className="text-xs font-medium text-text block">Auto-Sync On Launch & Market Updates</span>
                    <span className="text-[11px] text-muted block">
                      Background worker automatically checks for newly released models when Bark starts up.
                    </span>
                  </div>
                  <label className="relative inline-flex items-center cursor-pointer">
                    <input
                      type="checkbox"
                      checked={modelSyncReport?.autoSync ?? true}
                      onChange={(e) => void handleToggleAutoSync(e.target.checked)}
                      className="sr-only peer"
                    />
                    <div className="w-9 h-5 bg-white/[0.1] peer-focus-visible:outline peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent peer-focus-visible:ring-2 peer-focus-visible:ring-bg rounded-full peer peer-checked:after:translate-x-full peer-checked:after:border-white after:content-[''] after:absolute after:top-[2px] after:left-[2px] after:bg-white after:border-gray-300 after:border after:rounded-full after:h-4 after:w-4 after:transition-all peer-checked:bg-accent" />
                  </label>
                </div>

                {/* Provider Catalogs Grid */}
                <div className="pt-2 border-t border-border/40 space-y-2">
                  <span className="text-[10px] uppercase font-mono tracking-wider text-muted-dim block">
                    Discovered Provider Catalogs
                  </span>

                  <div className="grid grid-cols-1 sm:grid-cols-2 gap-2.5">
                    {(modelSyncReport?.providers ?? []).map((p) => {
                      const isExpanded = expandedProvider === p.id;
                      const customCount = (modelSyncReport?.customModels?.[p.id] ?? []).length;
                      return (
                        <div
                          key={p.id}
                          className="rounded-lg border border-border/60 bg-white/[0.015] hover:bg-white/[0.03] transition-colors p-3 space-y-2.5"
                        >
                          <div className="flex items-center justify-between">
                            <div className="flex items-center gap-2">
                              <ProviderIcon id={p.id} name={p.name} size={16} />
                              <span className="text-xs font-semibold text-text">{p.name}</span>
                            </div>
                            <div className="flex items-center gap-1.5">
                              <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-white/[0.06] text-text">
                                {p.count} models
                              </span>
                              <button
                                type="button"
                                onClick={() => setExpandedProvider(isExpanded ? null : p.id)}
                                className="text-muted hover:text-text p-1"
                                title={isExpanded ? "Collapse" : "Expand models"}
                              >
                                <Icon name={isExpanded ? "chevUp" : "chevDown"} size={12} />
                              </button>
                            </div>
                          </div>

                          <div className="flex items-center justify-between text-[11px] text-muted">
                            <span className="truncate">Source: {p.source}</span>
                            {customCount > 0 && (
                              <span className="text-accent text-[10px] font-mono">+{customCount} custom</span>
                            )}
                          </div>

                          {/* Expanded Model Pills */}
                          {isExpanded && (
                            <div className="space-y-2 pt-2 border-t border-border/30">
                              <div className="flex flex-wrap gap-1.5 max-h-48 overflow-y-auto pr-1">
                                {p.models.map((m) => {
                                  const isCustom = (modelSyncReport?.customModels?.[p.id] ?? []).includes(m);
                                  const isFrontier =
                                    m.includes("opus-5") ||
                                    m.includes("gpt-6") ||
                                    m.includes("gemini-4") ||
                                    m.includes("sol");
                                  return (
                                    <span
                                      key={m}
                                      className={`inline-flex items-center gap-1 text-[11px] font-mono px-2 py-0.5 rounded-md border ${
                                        isCustom
                                          ? "bg-accent/10 border-accent/30 text-accent"
                                          : isFrontier
                                          ? "bg-purple-500/10 border-purple-500/30 text-purple-300"
                                          : "bg-white/[0.04] border-border text-text"
                                      }`}
                                    >
                                      <span>{m}</span>
                                      {isFrontier && (
                                        <span className="text-[9px] uppercase px-1 py-0.2 bg-purple-500/20 rounded text-purple-300">
                                          Frontier
                                        </span>
                                      )}
                                      {isCustom && (
                                        <button
                                          type="button"
                                          onClick={() => void handleRemoveCustomModel(p.id, m)}
                                          className="text-muted hover:text-red-400 ml-0.5"
                                          title="Remove custom model"
                                        >
                                          ×
                                        </button>
                                      )}
                                    </span>
                                  );
                                })}
                              </div>

                              {/* Add Custom Model Input */}
                              <div className="flex items-center gap-1.5 pt-1">
                                <input
                                  type="text"
                                  placeholder={`Add model ID for ${p.name}…`}
                                  value={customModelInputs[p.id] ?? ""}
                                  onChange={(e) =>
                                    setCustomModelInputs({ ...customModelInputs, [p.id]: e.target.value })
                                  }
                                  onKeyDown={(e) => {
                                    if (e.key === "Enter") {
                                      e.preventDefault();
                                      void handleAddCustomModel(p.id);
                                    }
                                  }}
                                  className="bark-input text-xs font-mono py-1 flex-1"
                                />
                                <button
                                  type="button"
                                  onClick={() => void handleAddCustomModel(p.id)}
                                  className="bark-button text-xs py-1 px-2.5 shrink-0"
                                >
                                  + Add
                                </button>
                              </div>
                            </div>
                          )}
                        </div>
                      );
                    })}
                  </div>
                </div>
              </div>
            </Section>

            {updateStatus === "error" && (
              <Section
                title="Could not check for updates"
                description="GitHub's release feed did not respond. That is normal when offline, rate-limited, or behind a proxy."
              >
                <button
                  type="button"
                  className="bark-button"
                  onClick={() => void openExternalUrl("https://github.com/AkshatNaruka/barkcli/releases")}
                >
                  <Icon name="globe" size={12} />
                  Open the releases page
                </button>
              </Section>
            )}

            {/* Active Update / Download Card */}
            {updateStatus === "available" && latestRelease && (
              <Section
                title={`New Version Available: ${latestRelease.tag}`}
                description={`Published ${new Date(latestRelease.publishedAt).toLocaleDateString()}`}
              >
                <div className="rounded-xl border border-accent/40 bg-accent/[0.03] p-4 space-y-4">
                  <div className="space-y-1">
                    <h4 className="text-xs font-semibold text-text">{latestRelease.name}</h4>
                    <p className="text-[11px] text-muted leading-relaxed line-clamp-3 whitespace-pre-line">
                      {latestRelease.body}
                    </p>
                  </div>

                  {/* Action Buttons */}
                  <div className="flex flex-wrap items-center gap-2.5 pt-1">
                    <button
                      type="button"
                      onClick={() => void downloadUpdate()}
                      className="bark-primary text-xs flex items-center gap-1.5"
                    >
                      <Icon name="download" size={13} />
                      Download update
                    </button>
                    <button
                      type="button"
                      onClick={() => void openExternalUrl(latestRelease.htmlUrl)}
                      className="bark-button text-xs flex items-center gap-1"
                    >
                      <Icon name="globe" size={12} />
                      View on GitHub
                    </button>
                  </div>
                  <p className="text-[11px] leading-relaxed text-muted">
                    The signed installer opens in your browser. Replace the app in
                    Applications, then relaunch Bark. Your projects, threads, and settings stay
                    exactly where they are.
                  </p>

                  {/* Direct Assets */}
                  {latestRelease.assets.length > 0 && (
                    <div className="pt-2 border-t border-border/40 space-y-1.5">
                      <span className="text-[10px] uppercase font-mono tracking-wider text-muted-dim block">
                        Direct Download Assets
                      </span>
                      <div className="flex flex-wrap gap-2">
                        {latestRelease.assets.map((asset) => (
                          <a
                            key={asset.name}
                            href={asset.downloadUrl}
                            download
                            className="px-2.5 py-1 rounded bg-white/[0.04] hover:bg-white/[0.08] border border-border text-[11px] font-mono text-text flex items-center gap-1.5"
                          >
                            <Icon name="download" size={11} className="text-muted" />
                            <span>{asset.name}</span>
                            <span className="text-muted-dim">({(asset.size / (1024 * 1024)).toFixed(1)} MB)</span>
                          </a>
                        ))}
                      </div>
                    </div>
                  )}
                </div>
              </Section>
            )}

            <Section
              title="Release Channel"
              description="Choose release frequency and stability tier."
            >
              <div className="grid grid-cols-1 sm:grid-cols-3 gap-2.5 pt-1">
                {[
                  { id: "stable", title: "Stable", desc: "Production-ready releases verified with test gates." },
                  { id: "beta", title: "Beta", desc: "Early access preview builds with latest feature additions." },
                  { id: "nightly", title: "Nightly", desc: "Bleeding-edge automated builds from master branch." },
                ].map(({ id, title, desc }) => {
                  const active = updatePrefs.channel === id;
                  return (
                    <button
                      key={id}
                      type="button"
                      onClick={() => {
                        const next = { ...updatePrefs, channel: id as any };
                        setUpdatePrefs(next);
                        saveUpdatePreferences(next);
                        void checkUpdates(id as any);
                      }}
                      className={`flex flex-col gap-1 p-3 rounded-lg border text-left transition-all ${
                        active
                          ? "border-accent bg-accent/10 ring-1 ring-accent"
                          : "border-border hover:border-border-strong hover:bg-white/[0.02]"
                      }`}
                    >
                      <div className="flex items-center justify-between">
                        <strong className="text-xs font-medium text-text">{title}</strong>
                        {active && <Icon name="check" size={13} className="text-accent" />}
                      </div>
                      <span className="text-[11px] text-muted leading-tight">{desc}</span>
                    </button>
                  );
                })}
              </div>
            </Section>

            <Section
              title="CLI Quick Upgrade"
              description="Run in your terminal to update the standalone barkcli binary."
            >
              <div className="flex items-center gap-2 bg-[#0f0f11] border border-border rounded-lg p-2.5 text-xs font-mono">
                <span className="text-accent select-none">$</span>
                <span className="flex-1 truncate text-text">
                  curl -fsSL https://raw.githubusercontent.com/AkshatNaruka/barkcli/master/install.sh | sh
                </span>
                <button
                  type="button"
                  onClick={copyCliInstall}
                  className="bark-button text-xs py-1 px-2 shrink-0 flex items-center gap-1"
                >
                  <Icon name={copiedCliInstall ? "check" : "copy"} size={11} />
                  {copiedCliInstall ? "Copied" : "Copy"}
                </button>
              </div>
            </Section>

            <Section
              title="About & Creator"
              description="Bark is an open-source autonomous agent management layer created and maintained by Akshat Naruka."
            >
              <div className="rounded-xl border border-border bg-white/[0.02] p-4 flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                <div className="space-y-1">
                  <div className="flex items-center gap-2">
                    <strong className="text-sm font-semibold text-text">Akshat Naruka</strong>
                    <span className="text-[10px] font-mono px-2 py-0.5 rounded bg-accent/15 text-accent border border-accent/25">
                      @probiex007
                    </span>
                  </div>
                  <p className="text-[11px] text-muted leading-relaxed">
                    The management layer for AI agents. Free and open source under the MIT License.
                  </p>
                </div>

                <div className="flex flex-wrap items-center gap-2 shrink-0">
                  <button
                    type="button"
                    onClick={() => void openExternalUrl("https://x.com/probiex007")}
                    className="bark-button text-xs flex items-center gap-1.5"
                    title="Follow @probiex007 on X"
                  >
                    <svg aria-hidden="true" className="w-3 h-3 fill-current" viewBox="0 0 24 24">
                      <path d="M14.234 10.162 22.977 0h-2.072l-7.591 8.824L7.251 0H.258l9.168 13.343L.258 24H2.33l8.016-9.318L16.749 24h6.993zm-2.837 3.299-.929-1.329L3.076 1.56h3.182l5.965 8.532.929 1.329 7.754 11.09h-3.182z" />
                    </svg>
                    <span>@probiex007</span>
                  </button>
                  <button
                    type="button"
                    onClick={() => void openExternalUrl("https://github.com/AkshatNaruka/barkcli")}
                    className="bark-button text-xs flex items-center gap-1.5"
                    title="View Bark repository on GitHub"
                  >
                    <Icon name="branch" size={12} />
                    <span>GitHub</span>
                  </button>
                </div>
              </div>
            </Section>
          </>
        )}

        {/* 9. Board Section */}
        {section === "project" && (
          <>
            <Section title="Board" description="The name and description shown on this board.">
              <div className="settings-fields">
                <label>
                  <span>Title</span>
                  <input value={title} onChange={(event) => setTitle(event.target.value)} />
                </label>
                <label>
                  <span>Description</span>
                  <textarea
                    value={description}
                    onChange={(event) => setDescription(event.target.value)}
                    rows={2}
                    placeholder="What is this board for?"
                  />
                </label>
              </div>
            </Section>

            <Section
              title="Columns"
              description="Cards in a removed column move to the first column when you save."
            >
              <div className="settings-columns">
                {cols.map((column) => (
                  <div key={column.id} className="settings-column">
                    <span className="settings-column-id">{column.id}</span>
                    <input
                      value={column.name}
                      aria-label={`Name for ${column.id}`}
                      onChange={(event) => {
                        const value = event.target.value;
                        setCols((current) =>
                          current.map((item) =>
                            item.id === column.id ? { ...item, name: value } : item
                          )
                        );
                      }}
                    />
                    <button
                      type="button"
                      className="bark-button is-destructive"
                      onClick={() => removeColumn(column.id)}
                      disabled={cols.length <= 1}
                      title="Remove column"
                    >
                      <Icon name="trash" size={13} />
                    </button>
                  </div>
                ))}
              </div>
              <div className="settings-inline-actions">
                <button type="button" className="bark-button" onClick={addColumn}>
                  <Icon name="plus" size={12} />
                  Add column
                </button>
              </div>
            </Section>

            {ai && (
              <Section
                title="Board AI"
                description="Defaults for auto-assign and autonomous runs on this board."
              >
                <dl className="settings-facts">
                  <div>
                    <dt>Base URL</dt>
                    <dd>{ai.base_url || "default"}</dd>
                  </div>
                  <div>
                    <dt>Model</dt>
                    <dd>{ai.model || "default"}</dd>
                  </div>
                </dl>
              </Section>
            )}

            <div className="settings-actions">
              <button
                type="button"
                className="bark-primary"
                onClick={saveBoard}
                disabled={!dirty || !title.trim()}
              >
                Save changes
              </button>
              <button type="button" className="bark-button" onClick={resetBoard} disabled={!dirty}>
                Reset
              </button>
            </div>
          </>
        )}

        {/* 10. Diagnostics Section */}
        {section === "diagnostics" && (
          <>
            <Section
              title="Health check"
              description="Run a read-only check before asking an agent to work. The output is safe to share."
            >
              <div className="settings-inline-actions">
                <button type="button" className="bark-primary" onClick={() => void runDiagnostics()} disabled={diagnosticsBusy}>
                  {diagnosticsBusy ? "Running…" : "Run diagnostics"}
                </button>
                <button type="button" className="bark-button" onClick={() => void copyDiagnostics()} disabled={!diagnostics}>
                  Copy diagnostics
                </button>
              </div>
              {diagnostics && (
                <dl className="settings-facts is-diagnostics">
                  <div>
                    <dt>Project</dt>
                    <dd>
                      <span className={diagnostics.project?.is_git ? "is-ok" : "is-warn"}>
                        {diagnostics.project?.is_git ? "Git" : "No Git"}
                      </span>
                      <code>{diagnostics.project?.root || "unknown"}</code>
                    </dd>
                  </div>
                  <div>
                    <dt>Setup</dt>
                    <dd>{diagnostics.project?.setup?.complete ? "Complete" : "Needs setup"}</dd>
                  </div>
                  <div>
                    <dt>Agent hooks</dt>
                    <dd>{diagnostics.hooks?.installed ? "Installed" : "Not installed"}</dd>
                  </div>
                  <div>
                    <dt>Providers</dt>
                    <dd>
                      {diagnostics.providers?.filter((provider: ProviderStatus) => provider.available).length || 0}/
                      {diagnostics.providers?.length || 0} available ·{" "}
                      {diagnostics.providers?.filter((provider: ProviderStatus) => provider.authenticated === true).length || 0} signed in
                    </dd>
                  </div>
                  <div>
                    <dt>Boards</dt>
                    <dd>{diagnostics.validation?.all_valid ? "All valid" : "Validation issues"}</dd>
                  </div>
                  <div>
                    <dt>Server</dt>
                    <dd>
                      {diagnostics.ping?.version ? `v${diagnostics.ping.version}` : "not responding"}
                      {typeof diagnostics.ping?.uptime === "number" && (
                        <code>{Math.round(diagnostics.ping.uptime)}s uptime</code>
                      )}
                      {diagnostics.ping?.base && <code>{diagnostics.ping.base}</code>}
                    </dd>
                  </div>
                </dl>
              )}
            </Section>

            <Section
              title="Logs and terminal"
              description="These open native apps on this machine."
            >
              <div className="settings-inline-actions">
                <button type="button" className="bark-button" onClick={() => void openLogs()} disabled={!isDesktop()}>
                  Open server log
                </button>
                <button type="button" className="bark-button" onClick={() => void openTerminal()} disabled={!isDesktop()}>
                  Open project terminal
                </button>
              </div>
              {!isDesktop() && (
                <p className="settings-note">
                  Native logs and terminals are available in the Bark Mac app.
                </p>
              )}
            </Section>

            <Section
              title="Remote access"
              description="Bark is local-first. Share this URL only on a network you trust."
            >
              <div className="settings-copy-row">
                <input
                  readOnly
                  value={apiAccess().base}
                  aria-label="Server URL"
                />
                <button type="button" className="bark-button" onClick={() => void copyRemoteUrl()}>
                  Copy URL
                </button>
              </div>
              <p className="settings-note">
                Start with <code>barkcli serve --host 0.0.0.0</code> to reach this project
                from another device. API requests need <code>Authorization: Bearer</code> with
                the token stored in <code>.board/server-token</code> (mode 0600). API requests
                never accept tokens in the URL; open <code>/?token=…</code> once in a browser to
                exchange it for an HttpOnly session cookie.
              </p>
            </Section>
          </>
        )}
          </div>
        </div>
      </div>
    </div>
  );
}

