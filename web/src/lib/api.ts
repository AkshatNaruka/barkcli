import type {
  Board,
  CardContext,  HistoryEntry,
  SessionEntry,
  Sprint,
  MemoryEntry,
  ProjectFact,
  Spec,
  SpecCoverage,
  CheckpointEntry,
  ValidateBoardResult,
  DoctorBoardResult,
  DiffCard,
  DiffMoved,
  BlameEntry,
  ThreadEvent,
  ThreadSummary,
  ThreadDetail,
  ChatStart,
  ExecResult,
  RunRecord,
  RunDiff,
  RunGate,
  RunContext,
  ContextPack,
  DiscoveredSkill,
  RemoteSkill,
  SkillPreview,
  ToolPackage,
  ProviderStatus,
  ScheduleEntry,
  SessionTranscript,
  TaskDiff,
  RoleDef,
  AgentProfile,
  ProfileStatus,
  OrchestraSnapshot,
  ProductPlan,
  DispatchReport,
  AssignmentRecommendation,
  ReviewState,
  ReviewComment,
  Receipt,
  ReceiptVerification,
  QueueItem,
  RepoEntry,
  RepoFile,
  GitStatus,
  WorkingTreeDiff,
  EditorDetection,
  WorktreeInfo,
  PullRequestItem,
  PullRequestDetail,
  ProjectSnapshot,
  ProjectListEntry,
  Rule,
  OnboardResult,
  ProjectHooksState,
  ContributionAnalysis,
  ContributionKind,
  ContributionNode,
} from "./types";
import type { StoredSettings } from "./appSettings";
import { loadGeneralSettings } from "./appSettings";
import { isDemoMode } from "./demoMode";

type JsYamlModule = typeof import("js-yaml");
let jsYamlPromise: Promise<JsYamlModule> | null = null;
function loadJsYaml(): Promise<JsYamlModule> {
  if (!jsYamlPromise) {
    jsYamlPromise = import("js-yaml");
  }
  return jsYamlPromise;
}

// js-yaml parses ISO timestamps (due_date, created_at, ...) into Date objects.
// Convert them back to ISO strings so the UI can treat them as strings.
function reviveDates(obj: any): any {
  if (obj instanceof Date) return obj.toISOString();
  if (Array.isArray(obj)) return obj.map(reviveDates);
  if (obj && typeof obj === "object") {
    for (const k of Object.keys(obj)) obj[k] = reviveDates(obj[k]);
    return obj;
  }
  return obj;
}

async function parseBoardYaml(yaml: string): Promise<Board> {
  const { load: yamlParse } = await loadJsYaml();
  const board = reviveDates(yamlParse(yaml)) as Board;
  // Normalize fields that older board files don't carry.
  if (board.cards) {
    for (const c of board.cards) {
      c.links = c.links || [];
      c.acceptance_criteria = c.acceptance_criteria || [];
      c.checklist = c.checklist || [];
      c.comments = c.comments || [];
      c.attachments = c.attachments || [];
      c.labels = c.labels || [];
    }
  }
  return board;
}

// ── Smart History Bundles ──

export interface Bundle {
  id: string;
  title: string;
  kind: string;
  status: string;
  branch: string;
  commit_count: number;
  first_sha: string | null;
  last_sha: string | null;
  confidence: number;
  card_id: string | null;
  summary?: string;
  commits?: Array<{ sha: string; subject: string; author: string; date: string }>;
}

export async function fetchBundles(): Promise<{ bundles: Bundle[] }> {
  const res = await fetch("/api/bundles");
  if (!res.ok) throw new Error("Failed to fetch bundles");
  return res.json();
}

export async function scanBundles(): Promise<void> {
  const res = await fetch("/api/bundles/scan", { method: "POST" });
  if (!res.ok) throw new Error("Scan failed");
}

export async function approveBundle(id: string): Promise<void> {
  const res = await fetch(`/api/bundles/${id}/approve`, { method: "POST" });
  if (!res.ok) throw new Error("Approve failed");
}

export async function rejectBundle(id: string): Promise<void> {
  const res = await fetch(`/api/bundles/${id}/reject`, { method: "POST" });
  if (!res.ok) throw new Error("Reject failed");
}

export async function sealBundle(id: string): Promise<void> {
  const res = await fetch(`/api/bundles/${id}/seal`, { method: "POST" });
  if (!res.ok) throw new Error("Seal failed");
}

export async function fetchBundleTree(): Promise<string> {
  const res = await fetch("/api/bundles/tree");
  if (!res.ok) throw new Error("Failed to fetch tree");
  const data = await res.json();
  return data.tree || "";
}

export interface GitCommit {
  sha: string;
  parents: string[];
  subject: string;
  body: string;
  author: string;
  author_email: string;
  date: string;
  trailers: Array<[string, string]>;
  is_merge: boolean;
  is_empty: boolean;
  files_changed: string[];
  additions: number;
  deletions: number;
  patch_id?: string | null;
}

export interface GitCommitsResponse {
  branch: string;
  branches: string[];
  commits: GitCommit[];
}

export interface GitDiffResponse {
  sha: string;
  message: string;
  diff: string;
  files_changed: string[];
  additions: number;
  deletions: number;
}

export interface AssignCommitRequest {
  board_name?: string;
  commit_sha?: string;
  title: string;
  description?: string;
  column?: string;
  priority?: string;
  agent_id?: string;
  files_context?: string[];
  acceptance_criteria?: string[];
}

export interface AssignCommitResponse {
  card_id: string;
  task_id?: string;
  board_name: string;
  agent_id?: string;
  title: string;
  status: string;
}

export interface AgentItem {
  id: string;
  name: string;
  role: string;
  status: string;
}

// ── Access token & session ──
// The server always requires a token. Browsers exchange `/?token=…` once for
// an HttpOnly SameSite=Strict cookie (server redirect strips it from the URL);
// API requests attach `Authorization: Bearer` from the token returned by the
// protected `/api/auth/session` bootstrap endpoint. URLs never carry tokens.
function resolveToken(): string {
  try {
    const url = new URL(window.location.href);
    const fromUrl = url.searchParams.get("token") || "";
    if (fromUrl) {
      sessionStorage.setItem("barkcli-token", fromUrl);
      url.searchParams.delete("token");
      window.history.replaceState(window.history.state, "", url.pathname + url.search + url.hash);
    }
    return fromUrl || sessionStorage.getItem("barkcli-token") || "";
  } catch {
    return "";
  }
}

let TOKEN = resolveToken();

/** Live connection details for the local API this tab is talking to. */
export function apiAccess(): { base: string; token: string; tokenSet: boolean } {
  let base = "";
  try {
    base = window.location.origin;
  } catch {
    /* non-browser */
  }
  return { base, token: TOKEN, tokenSet: TOKEN.length > 0 };
}

// Auth is attached in the fetch wrapper below (bearer header) or carried by
// the HttpOnly session cookie; this helper keeps call sites readable.
function apiUrl(url: string): string {
  return url;
}

// Components are allowed to call `fetch("/api/...")` directly. Wrap fetch
// once so every same-origin API call gets the bearer token and credentials,
// and wait for the one-time session bootstrap before the first request.
const nativeFetch = window.fetch.bind(window);
let sessionReady: Promise<void> | null = null;

function ensureSession(): Promise<void> {
  if (sessionReady) return sessionReady;
  sessionReady = (async () => {
    if (TOKEN) return;
    try {
      if (isDemoMode()) return;
      const res = await nativeFetch("/api/auth/session", { credentials: "same-origin" });
      if (!res.ok) return;
      const data = await res.json();
      if (typeof data?.token === "string" && data.token) {
        TOKEN = data.token;
        try {
          sessionStorage.setItem("barkcli-token", TOKEN);
        } catch {}
      }
    } catch {
      /* static/demo host or server not reachable yet; requests will fail visibly */
    }
  })();
  return sessionReady;
}

window.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
  const url =
    typeof input === "string" ? input : input instanceof URL ? input.toString() : null;
  if (url && url.startsWith("/api/")) {
    return ensureSession().then(() => {
      const headers = new Headers(
        init?.headers ?? (input instanceof Request ? input.headers : undefined),
      );
      if (TOKEN) headers.set("Authorization", `Bearer ${TOKEN}`);
      return nativeFetch(input, {
        ...init,
        headers,
        credentials: init?.credentials ?? "same-origin",
      });
    });
  }
  return nativeFetch(input as RequestInfo, init);
}) as typeof window.fetch;

type ReloadListener = (version: number) => void;

let ws: WebSocket | null = null;
let wsReconnectTimer: ReturnType<typeof setTimeout> | null = null;
const wsListeners = new Set<ReloadListener>();
const vscodeReloadListeners = new Set<ReloadListener>();

// Detect VS Code environment
export const isVscode = typeof (window as any).acquireVsCodeApi === "function";
let vscodeApi: any = null;
if (isVscode) {
  vscodeApi = (window as any).acquireVsCodeApi();
}

//
// Public API
//
export async function fetchBoard(name?: string): Promise<Board | null> {
  if (isVscode && vscodeApi) {
    return fetchBoardVsCode();
  }
  return fetchBoardHttp(name);
}

export async function fetchBoards(): Promise<string[]> {
  if (isVscode && vscodeApi) return [];
  try {
    const res = await fetch(apiUrl("/api/boards"));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.boards) ? data.boards : [];
  } catch {
    return [];
  }
}

export async function saveBoard(board: Board, name?: string): Promise<void> {
  if (isVscode && vscodeApi) {
    return saveBoardVsCode(board);
  }
  return saveBoardHttp(board, name);
}

export async function fetchGitCommits(branch?: string, limit?: number): Promise<GitCommitsResponse> {
  const params = new URLSearchParams();
  if (branch) params.set("branch", branch);
  if (limit) params.set("limit", limit.toString());
  const res = await fetch(apiUrl(`/api/git/commits?${params.toString()}`));
  if (!res.ok) throw new Error("Failed to fetch git commits");
  return res.json();
}

export async function fetchCommitDiff(sha: string): Promise<GitDiffResponse> {
  const res = await fetch(apiUrl(`/api/git/diff/${encodeURIComponent(sha)}`));
  if (!res.ok) throw new Error("Failed to fetch commit diff");
  return res.json();
}

export async function assignCommitToAgent(payload: AssignCommitRequest): Promise<AssignCommitResponse> {
  const res = await fetch(apiUrl("/api/git/assign"), {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  if (!res.ok) {
    const err = await res.json().catch(() => ({}));
    throw new Error(err.message || "Failed to assign commit task");
  }
  return res.json();
}

export async function fetchAgentsList(): Promise<{ agents: AgentItem[] }> {
  const res = await fetch(apiUrl("/api/agents"));
  if (!res.ok) throw new Error("Failed to fetch agents");
  return res.json();
}

export async function fetchSprints(name?: string): Promise<Sprint[]> {
  if (isVscode && vscodeApi) {
    return fetchSprintsVsCode();
  }
  try {
    const q = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/sprints${q}`));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.sprints) ? data.sprints : [];
  } catch {
    return [];
  }
}

export async function startSprint(sprintName: string, end?: string): Promise<boolean> {
  if (isVscode && vscodeApi) return false;
  try {
    const res = await fetch(apiUrl("/api/sprints"), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: sprintName, end: end || null }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

export async function endSprint(sprintName?: string): Promise<boolean> {
  if (isVscode && vscodeApi) return false;
  try {
    const res = await fetch(apiUrl("/api/sprints/end"), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ name: sprintName || null }),
    });
    return res.ok;
  } catch {
    return false;
  }
}

export interface BoardConfig {
  ai: { base_url: string; model: string };
}

export async function fetchConfig(): Promise<BoardConfig | null> {
  if (isVscode && vscodeApi) return null;
  try {
    const res = await fetch(apiUrl("/api/config"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

// ── Liveness ──
// GET /api/ping is the one public /api route (an uptime monitor cannot hold a
// token). apiUrl() is harmless here — the query is simply ignored.
// The payload is dependency-free: no board/git reads, so a corrupt board can
// never make a live daemon look dead.
export interface PingResponse {
  status: string;
  timestamp: string;
  version: string;
  uptime_seconds: number;
  /** Commit the running binary was built from, when known. */
  build?: string;
}

export async function ping(): Promise<PingResponse> {
  const res = await fetch(apiUrl("/api/ping"));
  if (!res.ok) throw new Error(`ping failed: ${res.status}`);
  return res.json();
}

export async function fetchCardContext(cardId: string): Promise<CardContext | null> {
  if (isVscode && vscodeApi) {
    return fetchCardContextVsCode(cardId);
  }
  try {
    const res = await fetch(apiUrl("/api/context"));
    if (!res.ok) return null;
    const data = await res.json();
    return data.cards?.[cardId] ?? null;
  } catch {
    return null;
  }
}

export async function fetchContext(): Promise<{ cards: Record<string, CardContext> } | null> {
  if (isVscode && vscodeApi) return null;
  try {
    const res = await fetch(apiUrl("/api/context"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchHistory(
  cardId?: string,
  limit?: number,
  boardName?: string
): Promise<HistoryEntry[]> {
  if (isVscode && vscodeApi) {
    return fetchHistoryVsCode(cardId);
  }
  try {
    const params = new URLSearchParams();
    if (cardId) params.set("card", cardId);
    if (limit) params.set("limit", String(limit));
    if (boardName) params.set("name", boardName);
    const qs = params.toString();
    const res = await fetch(apiUrl(`/api/history${qs ? `?${qs}` : ""}`));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.entries) ? data.entries : [];
  } catch {
    return [];
  }
}

export async function fetchSessions(
  limit?: number,
  q?: string,
  agent?: string,
  cardId?: string,
  boardName?: string
): Promise<SessionEntry[]> {
  if (isVscode && vscodeApi) {
    return fetchSessionsVsCode();
  }
  try {
    const params = new URLSearchParams();
    if (limit) params.set("limit", String(limit));
    if (q) params.set("q", q);
    if (agent) params.set("agent", agent);
    if (cardId) params.set("card_id", cardId);
    if (boardName) params.set("name", boardName);
    const qs = params.toString() ? `?${params.toString()}` : "";
    const res = await fetch(apiUrl(`/api/sessions${qs}`));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.sessions) ? data.sessions : [];
  } catch {
    return [];
  }
}

export async function fetchSessionStats(name?: string): Promise<{ total_sessions: number; total_files_touched: number; unique_agents: number; average_files_per_session: number } | null> {
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/sessions/stats${qs}`));
    if (!res.ok) return null;
    const data = await res.json();
    if (data && typeof data.total_sessions === "number" && typeof data.average_files_per_session === "number") {
      return data;
    }
    return null;
  } catch {
    return null;
  }
}

export async function fetchAgenda(name?: string): Promise<{ board_name: string; today: string; overdue_count: number; today_count: number; upcoming_count: number; backlog_count: number; total_active: number } | null> {
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/agenda${qs}`));
    if (!res.ok) return null;
    const data = await res.json();
    if (data && typeof data.today === "string") {
      return data;
    }
    return null;
  } catch {
    return null;
  }
}

export async function fetchReportsData(name?: string): Promise<{
  board_name: string;
  total_cards: number;
  completed_cards: number;
  in_progress_cards: number;
  blocked_cards: number;
  todo_cards: number;
  completion_rate: number;
  total_effort: number;
  completed_effort: number;
  by_priority: Record<string, number>;
  by_column: Record<string, number>;
} | null> {
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/reports${qs}`));
    if (!res.ok) return null;
    const data = await res.json();
    if (data && typeof data.completion_rate === "number") {
      return data;
    }
    return null;
  } catch {
    return null;
  }
}

export async function syncContext(): Promise<boolean> {
  if (isVscode && vscodeApi) {
    vscodeApi?.postMessage({ type: "syncContext" });
    return true;
  }
  try {
    const res = await fetch(apiUrl("/api/context/sync"), { method: "POST" });
    return res.ok;
  } catch {
    return false;
  }
}

export async function clearContext(): Promise<boolean> {
  if (isVscode && vscodeApi) return false;
  try {
    const res = await fetch(apiUrl("/api/context/clear"), { method: "POST" });
    return res.ok;
  } catch {
    return false;
  }
}

export async function getVoiceStatus(): Promise<{ supported: boolean; recording: boolean; duration_secs?: number }> {
  if (isDemoMode()) {
    return { supported: true, recording: false, duration_secs: 0 };
  }
  try {
    const res = await fetch(apiUrl("/api/voice/status"));
    if (!res.ok) return { supported: false, recording: false };
    return res.json();
  } catch {
    return { supported: false, recording: false };
  }
}

export async function startVoiceRecording(): Promise<boolean> {
  if (isDemoMode()) return true;
  const res = await fetch(apiUrl("/api/voice/start"), { method: "POST" });
  if (!res.ok) {
    const errData = await res.json().catch(() => null);
    throw new Error(errData?.error || `Failed to start recording with status ${res.status}`);
  }
  return true;
}

export async function stopVoiceRecording(): Promise<{ text: string; engine?: string }> {
  if (isDemoMode()) {
    return { text: "Voice input demo mode transcript.", engine: "demo" };
  }
  const res = await fetch(apiUrl("/api/voice/stop"), { method: "POST" });
  if (!res.ok) {
    const errData = await res.json().catch(() => null);
    throw new Error(errData?.error || `Failed to stop recording with status ${res.status}`);
  }
  return res.json();
}

export async function cancelVoiceRecording(): Promise<void> {
  if (isDemoMode()) return;
  try {
    await fetch(apiUrl("/api/voice/cancel"), { method: "POST" });
  } catch {
    /* ignore */
  }
}

export async function transcribeVoiceAudio(audioBlob: Blob): Promise<{ text: string; engine?: string }> {
  if (isDemoMode()) {
    return { text: "Voice input demo mode transcript.", engine: "demo" };
  }
  const buffer = await audioBlob.arrayBuffer();
  const bytes = new Uint8Array(buffer);
  let binary = "";
  const len = bytes.byteLength;
  for (let i = 0; i < len; i++) {
    binary += String.fromCharCode(bytes[i]);
  }
  const base64 = btoa(binary);
  const res = await fetch(apiUrl("/api/voice/transcribe"), {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      audio_base64: base64,
      mime_type: audioBlob.type || "audio/webm",
    }),
  });
  if (!res.ok) {
    const errData = await res.json().catch(() => null);
    throw new Error(errData?.error || `Transcription failed with status ${res.status}`);
  }
  return res.json();
}

export async function codeSearch(query: string): Promise<
  { path: string; symbols: string[]; cards: string[] }[]
> {
  try {
    const res = await fetch(apiUrl(`/api/code?q=${encodeURIComponent(query)}`));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.results) ? data.results : [];
  } catch {
    return [];
  }
}

// ── Reload callback (for external file changes) ──

function teardownWs(): void {
  if (wsReconnectTimer !== null) {
    clearTimeout(wsReconnectTimer);
    wsReconnectTimer = null;
  }
  if (ws) {
    const socket = ws;
    ws = null;
    socket.onmessage = null;
    socket.onclose = null;
    socket.onerror = null;
    socket.onopen = null;
    try {
      socket.close();
    } catch {}
  }
}

function ensureWsConnected(): void {
  if (wsListeners.size === 0 || ws !== null) return;
  if (wsReconnectTimer !== null) {
    clearTimeout(wsReconnectTimer);
    wsReconnectTimer = null;
  }
  const proto = location.protocol === "https:" ? "wss" : "ws";
  try {
    const socket = new WebSocket(`${proto}://${location.host}/ws`);
    ws = socket;
    socket.onmessage = (e) => {
      if (ws !== socket) return;
      try {
        const msg = JSON.parse(e.data);
        if (msg?.type === "reload") {
          const version = Number(msg.version) || 0;
          for (const listener of Array.from(wsListeners)) {
            if (!wsListeners.has(listener)) continue;
            try {
              listener(version);
            } catch {}
          }
        } else if (
          typeof msg?.type === "string" &&
          msg.type.startsWith("contribution_")
        ) {
          window.dispatchEvent(new CustomEvent("bark-contribution", { detail: msg }));
        }
      } catch {}
    };
    socket.onclose = () => {
      if (ws === socket) {
        ws = null;
      }
      if (wsListeners.size === 0 || wsReconnectTimer !== null) return;
      wsReconnectTimer = setTimeout(() => {
        wsReconnectTimer = null;
        ensureWsConnected();
      }, 3000);
    };
  } catch {}
}

export function connectWs(onReload: (version: number) => void): () => void {
  if (isVscode) {
    // VS Code: callbacks are invoked by the global message listener
    // only for *subsequent* loads (external file changes, not initial)
    const listener: ReloadListener = (version) => onReload(version);
    vscodeReloadListeners.add(listener);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      vscodeReloadListeners.delete(listener);
    };
  }
  if (isDemoMode()) {
    // Demo mode (GitHub Pages / static hosting): no server to watch;
    // reloads come from the in-browser demo store instead.
    let disposed = false;
    let cleanup: (() => void) | null = null;
    void import("./demo").then(({ onDemoChange }) => {
      if (disposed) return;
      cleanup = onDemoChange(onReload);
    });
    return () => {
      disposed = true;
      cleanup?.();
    };
  }
  // Browser mode: reference-counted shared WebSocket
  const listener: ReloadListener = (version) => onReload(version);
  const wasEmpty = wsListeners.size === 0;
  wsListeners.add(listener);
  if (wasEmpty) {
    ensureWsConnected();
  }
  let active = true;
  return () => {
    if (!active) return;
    active = false;
    wsListeners.delete(listener);
    if (wsListeners.size === 0) {
      teardownWs();
    }
  };
}

// ── HTTP-based API (browser mode) ──

async function fetchBoardHttp(name?: string): Promise<Board | null> {
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/board${qs}`));
    if (!res.ok) throw new Error("Failed to load board");
    const data = await res.json();
    return await parseBoardYaml(data.yaml);
  } catch (e) {
    console.error("barkcli: fetchBoard failed", e);
    return null;
  }
}

async function saveBoardHttp(board: Board, name?: string): Promise<void> {
  try {
    const { dump: yamlDump } = await loadJsYaml();
    const yaml = yamlDump(board, { indent: 2, lineWidth: -1 });
    await fetch(apiUrl("/api/board"), {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ yaml, name: name || null }),
    });
  } catch (e) {
    console.error("barkcli: saveBoard failed", e);
  }
}

// ── VS Code API (postMessage bridge) ──

let pendingBoardVsCode: Board | null = null;
let pendingBoardLoadPromise: Promise<Board | null> | null = null;
let vscodeLoadSeq = 0;
let initialLoadDone = false;

// Single global listener: handles ALL 'load' messages from the extension.
// On first load: just stores the parsed board.
// On subsequent loads (external changes): also triggers the reload callback.
window.addEventListener("message", (event) => {
  const msg = event.data;
  if (msg?.type === "load") {
    const seq = ++vscodeLoadSeq;
    const wasInitialDone = initialLoadDone;
    initialLoadDone = true;
    pendingBoardLoadPromise = parseBoardYaml(msg.yaml)
      .then((parsed) => {
        if (seq === vscodeLoadSeq) {
          pendingBoardVsCode = parsed;
        }
        return pendingBoardVsCode;
      })
      .catch(() => pendingBoardVsCode);
    if (wasInitialDone && vscodeReloadListeners.size > 0) {
      const version = Date.now();
      for (const listener of Array.from(vscodeReloadListeners)) {
        if (!vscodeReloadListeners.has(listener)) continue;
        try {
          listener(version);
        } catch {}
      }
    }
  }
  if (msg?.type === "gitInfo" && gitInfoResolve) {
    gitInfoResolve({ branch: msg.branch, lastCommit: msg.lastCommit, authors: msg.authors });
    gitInfoResolve = null;
  }
  if (msg?.type === "cardHistory") {
    const resolve = historyResolves.get(msg.cardId);
    if (resolve) {
      resolve(msg.entries || []);
      historyResolves.delete(msg.cardId);
    }
  }
  if (msg?.type === "sprints" && sprintsResolve) {
    sprintsResolve(Array.isArray(msg.sprints) ? msg.sprints : []);
    sprintsResolve = null;
  }
  if (msg?.type === "cardContext") {
    const resolve = contextResolves.get(msg.cardId);
    if (resolve) {
      resolve(msg.context || null);
      contextResolves.delete(msg.cardId);
    }
  }
  if (msg?.type === "history" && historyResolve) {
    historyResolve(Array.isArray(msg.entries) ? msg.entries : []);
    historyResolve = null;
  }
  if (msg?.type === "sessions" && sessionsResolve) {
    sessionsResolve(Array.isArray(msg.sessions) ? msg.sessions : []);
    sessionsResolve = null;
  }
});

async function fetchBoardVsCode(): Promise<Board | null> {
  // If an async YAML parse is already in flight, await it so initial board state is never dropped.
  if (pendingBoardLoadPromise) {
    const loaded = await pendingBoardLoadPromise;
    if (loaded) return loaded;
  }
  // If we already loaded (e.g. via external change), return cached
  if (pendingBoardVsCode && initialLoadDone) return pendingBoardVsCode;

  // Request initial data from the extension
  vscodeApi?.postMessage({ type: "ready" });

  return new Promise((resolve) => {
    let settled = false;
    const finish = (board: Board | null) => {
      if (settled) return;
      settled = true;
      clearInterval(interval);
      clearTimeout(timeout);
      resolve(board);
    };
    const check = () => {
      if (pendingBoardVsCode) {
        finish(pendingBoardVsCode);
        return true;
      }
      if (pendingBoardLoadPromise) {
        void pendingBoardLoadPromise.then((board) => {
          if (board) finish(board);
        });
      }
      return false;
    };
    const interval = setInterval(() => { check(); }, 100);
    const timeout = setTimeout(() => { finish(pendingBoardVsCode); }, 5000);
    check();
  });
}

async function saveBoardVsCode(board: Board): Promise<void> {
  const { dump: yamlDump } = await loadJsYaml();
  const yaml = yamlDump(board, { indent: 2, lineWidth: -1 });
  vscodeApi?.postMessage({ type: "save", yaml });
}

// ── Git info + Card history (VS Code mode) ──

export interface GitInfo { branch: string; lastCommit: string; authors: string[] }

export function requestGitInfo() { vscodeApi?.postMessage({ type: "getGitInfo" }); }
export function requestCardHistory(cardId: string) { vscodeApi?.postMessage({ type: "getCardHistory", cardId }); }

let gitInfoResolve: ((v: GitInfo) => void) | null = null;
const historyResolves = new Map<string, (entries: any[]) => void>();

export function getGitInfo(): Promise<GitInfo> {
  return new Promise((resolve) => {
    requestGitInfo();
    gitInfoResolve = resolve;
  });
}

export function getCardHistory(cardId: string): Promise<any[]> {
  if (isDemoMode()) {
    return import("./demo").then(({ getDemoCardHistory }) => getDemoCardHistory(cardId));
  }
  if (isVscode && vscodeApi) {
    requestCardHistory(cardId);
    return new Promise((resolve) => {
      historyResolves.set(cardId, resolve);
    });
  }
  // Plain browser mode: fall back to the HTTP history endpoint.
  return fetchHistory(cardId, 50);
}

// ── Sprints (VS Code mode) ──

let sprintsResolve: ((s: Sprint[]) => void) | null = null;

function fetchSprintsVsCode(): Promise<Sprint[]> {
  vscodeApi?.postMessage({ type: "getSprints" });
  return new Promise((resolve) => {
    sprintsResolve = resolve;
    setTimeout(() => {
      if (sprintsResolve) {
        sprintsResolve([]);
        sprintsResolve = null;
      }
    }, 3000);
  });
}

// ── Context / History / Sessions (VS Code mode) ──

const contextResolves = new Map<string, (c: CardContext | null) => void>();
let historyResolve: ((h: HistoryEntry[]) => void) | null = null;
let sessionsResolve: ((s: SessionEntry[]) => void) | null = null;

function fetchCardContextVsCode(cardId: string): Promise<CardContext | null> {
  vscodeApi?.postMessage({ type: "getCardContext", cardId });
  return new Promise((resolve) => {
    contextResolves.set(cardId, resolve);
    setTimeout(() => {
      if (contextResolves.has(cardId)) {
        contextResolves.delete(cardId);
        resolve(null);
      }
    }, 3000);
  });
}

function fetchHistoryVsCode(cardId?: string): Promise<HistoryEntry[]> {
  vscodeApi?.postMessage({ type: "getHistory", cardId });
  return new Promise((resolve) => {
    historyResolve = resolve;
    setTimeout(() => {
      if (historyResolve) {
        historyResolve([]);
        historyResolve = null;
      }
    }, 3000);
  });
}

function fetchSessionsVsCode(): Promise<SessionEntry[]> {
  vscodeApi?.postMessage({ type: "getSessions" });
  return new Promise((resolve) => {
    sessionsResolve = resolve;
    setTimeout(() => {
      if (sessionsResolve) {
        sessionsResolve([]);
        sessionsResolve = null;
      }
    }, 3000);
  });
}

export async function openInEditor(
  path: string,
  line?: number,
  runId?: string,
  editor?: string
): Promise<{ opened: boolean; editor?: { name: string; id: string } } | null> {
  if (isVscode) {
    vscodeApi?.postMessage({ type: "openFile", path, line: line ?? 0 });
    return { opened: true };
  }
  // Respect the editor chosen in Settings when the caller has no preference.
  const preferred = editor || loadGeneralSettings().defaultEditor;
  return postJson("/api/open", { path, line, run_id: runId, editor: preferred });
}

export function openFileInEditor(path: string, line?: number) {
  if (isVscode) {
    vscodeApi?.postMessage({ type: "openFile", path, line: line ?? 0 });
    return;
  }
  void openInEditor(path, line);
}

// ── Memory API ──

export async function fetchMemory(name?: string, q?: string, tier?: string, limit?: number): Promise<{ memories: MemoryEntry[]; total: number }> {
  if (isVscode) return { memories: [], total: 0 };
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    if (q) params.set("q", q);
    if (tier) params.set("tier", tier);
    if (limit) params.set("limit", String(limit));
    const qs = params.toString();
    const res = await fetch(apiUrl(`/api/memory${qs ? `?${qs}` : ""}`));
    if (!res.ok) return { memories: [], total: 0 };
    return await res.json();
  } catch { return { memories: [], total: 0 }; }
}

export async function addMemory(content: string, tier?: string, tags?: string[], source?: string, name?: string): Promise<MemoryEntry | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ content, tier, tags, source }),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function deleteMemory(id: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory/${id}?${params.toString()}`), { method: "DELETE" });
    return res.ok;
  } catch { return false; }
}

export async function fetchMemoryStats(name?: string): Promise<{ total: number; by_tier: Record<string, number>; facts: number }> {
  if (isVscode) return { total: 0, by_tier: {}, facts: 0 };
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory/stats?${params.toString()}`));
    if (!res.ok) return { total: 0, by_tier: {}, facts: 0 };
    return await res.json();
  } catch { return { total: 0, by_tier: {}, facts: 0 }; }
}

export async function addFact(fact: string, category?: string, confidence?: number, sources?: string[], name?: string): Promise<ProjectFact | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory/fact?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ fact, category, confidence, sources }),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function fetchFacts(name?: string, category?: string): Promise<ProjectFact[]> {
  if (isVscode) return [];
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    if (category) params.set("category", category);
    const res = await fetch(apiUrl(`/api/memory/facts?${params.toString()}`));
    if (!res.ok) return [];
    const data = await res.json();
    return data.facts || [];
  } catch { return []; }
}

export async function ingestMemory(name?: string): Promise<{ sessions_ingested: number; memories_added: number; consolidated: boolean } | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory/ingest?${params.toString()}`), { method: "POST" });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function consolidateMemory(name?: string): Promise<{ promoted: number; compressed: boolean; evicted: number } | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/memory/consolidate?${params.toString()}`), { method: "POST" });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

// ── Context file API (living project_context.md) ──

export interface ContextFileBlock {
  id: string;
  heading: string;
  src: string;
  updated: string;
  staleness: number;
  manual: boolean;
  tokens: number;
  body: string;
}

export interface AgentFileState {
  id: string;
  label: string;
  path: string;
  style: "import" | "pointer";
  status: "created" | "updated" | "synced" | "outdated" | "unwired" | "missing" | "failed";
  error?: string;
}

export interface ContextFileResponse {
  exists: boolean;
  generated?: boolean;
  board: string;
  file?: string;
  content?: string;
  blocks?: ContextFileBlock[];
  total_tokens?: number;
  budget_tokens?: number;
  last_run?: string | null;
  evicted_last_run?: string[];
  agent_files?: AgentFileState[];
  hint?: string;
}

export interface DigestReport {
  regenerated: boolean;
  board: string;
  tokens: number;
  added: string[];
  rewritten: string[];
  evicted: string[];
  preserved_manual: string[];
  flagged_stale: string[];
}

export async function fetchContextFile(name?: string): Promise<ContextFileResponse | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/context/file?${params.toString()}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function digestContextFile(name?: string, polish = false): Promise<DigestReport | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    if (polish) params.set("polish", "1");
    const res = await fetch(apiUrl(`/api/context/file/digest?${params.toString()}`), { method: "POST" });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function wireAgentFiles(name?: string, all = false): Promise<AgentFileState[] | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    if (all) params.set("all", "1");
    const res = await fetch(apiUrl(`/api/context/wire?${params.toString()}`), { method: "POST" });
    if (!res.ok) return null;
    const body = await res.json();
    return (body.files as AgentFileState[]) || [];
  } catch { return null; }
}

// ── Brain API ──

export interface NodeEvidence {
  files?: string[];
  symbols?: string[];
  commit_sha?: string;
  session_id?: string;
}

export type BrainNodeKind =
  | "subsystem"
  | "module"
  | "service"
  | "api"
  | "model"
  | "decision"
  | "convention"
  | "pitfall"
  | "invariant"
  | "fact"
  | "memory"
  | "session"
  | "card"
  | "agent";

export interface BrainNode {
  id: string;
  label: string;
  kind: BrainNodeKind;
  tier?: string;
  importance: number;
  access_count: number;
  tags: string[];
  created_at: string;
  description?: string;
  evidence?: NodeEvidence;
}

export type BrainEdgeKind =
  | "depends_on"
  | "calls"
  | "contains"
  | "implements"
  | "constrained_by"
  | "addresses"
  | "tested_by"
  | "related"
  | "derived_from"
  | "touched_card"
  | "same_session"
  | "produced_by"
  | "fact_of";

export interface BrainEdge {
  from: string;
  to: string;
  kind: BrainEdgeKind | string;
  weight: number;
}

export async function fetchBrain(name?: string): Promise<{ nodes: BrainNode[]; edges: BrainEdge[] }> {
  if (isVscode) return { nodes: [], edges: [] };
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/brain?${params.toString()}`));
    if (!res.ok) return { nodes: [], edges: [] };
    return await res.json();
  } catch { return { nodes: [], edges: [] }; }
}

export async function fetchBrainNode(id: string, name?: string): Promise<{ node: BrainNode; neighbors: BrainNode[] } | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/brain/node/${encodeURIComponent(id)}?${params.toString()}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

// ── Specs API ──

export async function fetchSpecs(name?: string): Promise<Spec[]> {
  if (isVscode) return [];
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs?${params.toString()}`));
    if (!res.ok) return [];
    const data = await res.json();
    return data.specs || [];
  } catch { return []; }
}

export async function fetchSpec(specId: string, name?: string): Promise<Spec | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs/${specId}?${params.toString()}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function createSpec(title: string, description?: string, priority?: string, tags?: string[], name?: string): Promise<Spec | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ title, description, priority, tags }),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function updateSpec(specId: string, data: { status?: string; priority?: string; description?: string; title?: string }, name?: string): Promise<Spec | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs/${specId}?${params.toString()}`), {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(data),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function deleteSpec(specId: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs/${specId}?${params.toString()}`), { method: "DELETE" });
    return res.ok;
  } catch { return false; }
}

export async function addRequirement(specId: string, title: string, description?: string, acceptanceCriteria?: string[], name?: string): Promise<Spec | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs/${specId}/requirements?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ title, description, acceptance_criteria: acceptanceCriteria }),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function fetchSpecCoverage(name?: string): Promise<SpecCoverage | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/specs/coverage?${params.toString()}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

// ── Checkpoints API ──

export async function fetchCheckpoints(name?: string): Promise<CheckpointEntry[]> {
  if (isVscode) return [];
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/checkpoints?${params.toString()}`));
    if (!res.ok) return [];
    const data = await res.json();
    return data.checkpoints || [];
  } catch { return []; }
}

export async function saveCheckpoint(label?: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/checkpoints?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ label }),
    });
    return res.ok;
  } catch { return false; }
}

export async function restoreCheckpoint(id: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/checkpoints/${id}/restore?${params.toString()}`), { method: "POST" });
    return res.ok;
  } catch { return false; }
}

// ── Undo/Diff/Blame API ──

export async function undo(name?: string): Promise<{ ok: boolean; undid?: string; card_id?: string }> {
  if (isVscode) return { ok: false };
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/undo?${params.toString()}`), { method: "POST" });
    if (!res.ok) return { ok: false };
    return await res.json();
  } catch { return { ok: false }; }
}

export async function fetchDiff(name?: string): Promise<{ added: DiffCard[]; removed: DiffCard[]; moved: DiffMoved[] }> {
  if (isVscode) return { added: [], removed: [], moved: [] };
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/diff?${params.toString()}`));
    if (!res.ok) return { added: [], removed: [], moved: [] };
    return await res.json();
  } catch { return { added: [], removed: [], moved: [] }; }
}

export async function fetchBlame(cardId: string, name?: string): Promise<BlameEntry[]> {
  if (isVscode) return [];
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/blame/${cardId}?${params.toString()}`));
    if (!res.ok) return [];
    const data = await res.json();
    return data.entries || [];
  } catch { return []; }
}

export async function saveSnapshot(label: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/snapshot?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ label }),
    });
    return res.ok;
  } catch { return false; }
}

// ── Import/Export API ──

export async function exportBoard(name?: string, format?: string): Promise<string | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    if (format) params.set("format", format);
    const res = await fetch(apiUrl(`/api/export?${params.toString()}`));
    if (!res.ok) return null;
    return await res.text();
  } catch { return null; }
}

export async function importBoard(data: string, format: "yaml" | "json", name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const body = format === "json" ? { json: data } : { yaml: data };
    const res = await fetch(apiUrl(`/api/import?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    return res.ok;
  } catch { return false; }
}

// ── Validate/Doctor API ──

export async function validateBoards(): Promise<{ boards: ValidateBoardResult[]; all_valid: boolean }> {
  if (isVscode) return { boards: [], all_valid: true };
  try {
    const res = await fetch(apiUrl("/api/validate"));
    if (!res.ok) return { boards: [], all_valid: true };
    return await res.json();
  } catch { return { boards: [], all_valid: true }; }
}

export async function doctorBoards(): Promise<{ boards: DoctorBoardResult[]; fixed: number }> {
  if (isVscode) return { boards: [], fixed: 0 };
  try {
    const res = await fetch(apiUrl("/api/doctor"), { method: "POST" });
    if (!res.ok) return { boards: [], fixed: 0 };
    return await res.json();
  } catch { return { boards: [], fixed: 0 }; }
}

// ── Board CRUD API ──

export async function createBoard(title: string, description?: string, columns?: string[]): Promise<string | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/boards/create"), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ title, description, columns }),
    });
    if (!res.ok) return null;
    const data = await res.json();
    return data.name || null;
  } catch { return null; }
}

export async function deleteBoard(name: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const res = await fetch(apiUrl(`/api/boards/${encodeURIComponent(name)}`), { method: "DELETE" });
    return res.ok;
  } catch { return false; }
}

// ── Card Comment API ──

export async function addComment(cardId: string, author: string, text: string, name?: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/board/cards/${cardId}/comments?${params.toString()}`), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ author, text }),
    });
    return res.ok;
  } catch { return false; }
}

// ── Documentation API ──

export interface DocEntry {
  slug: string;
  title: string;
}

export async function fetchDocs(): Promise<DocEntry[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/docs"));
    if (!res.ok) return [];
    const data = await res.json();
    return data.docs || [];
  } catch { return []; }
}

export async function fetchDoc(slug: string): Promise<string | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/docs/${encodeURIComponent(slug)}`));
    if (!res.ok) return null;
    const data = await res.json();
    return data.content || null;
  } catch { return null; }
}

// ── Mind & Skills API (v0.3.0) ──

export async function fetchMind(name?: string): Promise<any | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams();
    if (name) params.set("name", name);
    const res = await fetch(apiUrl(`/api/mind${params.toString() ? `?${params.toString()}` : ""}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function fetchSkills(): Promise<any[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/skills"));
    if (!res.ok) return [];
    const data = await res.json();
    return data.skills || [];
  } catch { return []; }
}

// ── Autopilot API (agent-driven loop with human gates) ──

export interface AutopilotStatus {
  board: string;
  phase: string | { [k: string]: any };
  phase_label: string;
  needs_human: boolean;
  human_prompt: string | null;
  agent_action: string | null;
  counts: {
    todo_unplanned: number;
    pending_proposals: number;
    queue_pending: number;
    queue_active: number;
    in_review: number;
    blocked: number;
  };
}

export interface PlanProposal {
  card_id: string;
  card_title: string;
  proposed_at: string;
  proposed_by: string;
  requirements: { title: string; acceptance_criteria: string[]; effort: number }[];
  children: {
    title: string;
    description: string;
    priority: string;
    effort: number;
    labels: string[];
    acceptance_criteria: string[];
    test_command?: string;
    target_files?: string[];
  }[];
  estimated_total_effort: number;
  risk_level: string;
  rationale: string;
  summary?: string;
  research?: string[];
  risks?: string[];
  target_files?: string[];
}

async function postJson(url: string, body: any): Promise<any | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(url), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function fetchAutopilotStatus(name?: string): Promise<AutopilotStatus | null> {
  if (isVscode) return null;
  try {
    const params = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/autopilot/status${params}`));
    if (!res.ok) return null;
    return await res.json();
  } catch { return null; }
}

export async function submitIntent(text: string, kind?: string, name?: string, backend?: string, autoRun?: boolean): Promise<any | null> {
  return postJson("/api/intake", { text, kind, board: name, backend, auto_run: autoRun });
}

export async function createAndRunTask(payload: {
  title: string;
  description?: string;
  kind?: string;
  backend?: string;
  priority?: string;
  board?: string;
  acceptance_criteria?: string[];
}): Promise<any | null> {
  return postJson("/api/tasks/create-and-run", payload);
}

export async function cardPlanAndRun(cardId: string, backend?: string, name?: string): Promise<any | null> {
  return postJson(`/api/board/cards/${encodeURIComponent(cardId)}/plan-and-run`, { board: name, backend });
}

export async function proposePlan(cardId: string, name?: string): Promise<PlanProposal | null> {
  return postJson("/api/autopilot/propose", { card_id: cardId, board: name, by: "web" });
}

export async function approvePlan(cardId: string, name?: string): Promise<any | null> {
  return postJson("/api/autopilot/approve", { card_id: cardId, board: name });
}

export async function rejectPlan(cardId: string, reason?: string, name?: string): Promise<any | null> {
  return postJson("/api/autopilot/reject", { card_id: cardId, reason, board: name });
}

export async function runReview(name?: string): Promise<any | null> {
  return postJson("/api/review", { board: name, all: true, auto: true });
}

export async function fetchThreads(name?: string): Promise<ThreadSummary[]> {
  if (isVscode) return [];
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/threads${qs}`));
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function fetchThread(id: string, name?: string): Promise<ThreadDetail | null> {
  if (isVscode) return null;
  try {
    const qs = name ? `?name=${encodeURIComponent(name)}` : "";
    const res = await fetch(apiUrl(`/api/threads/${encodeURIComponent(id)}${qs}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function createThread(payload: {
  text: string;
  kind?: string;
  backend?: string;
  model?: string;
  mode?: string;
  board?: string;
  project_root?: string;
  project_name?: string;
  workspace_strategy?: string;
}): Promise<any | null> {
  return postJson("/api/threads", payload);
}

export interface ThreadMutationResult {
  ok: boolean;
  error?: string;
  threadId?: string;
  card?: any;
}

async function mutateJson(
  url: string,
  method: "PATCH" | "POST" | "DELETE",
  body?: unknown
): Promise<{ ok: boolean; data?: any; error?: string }> {
  if (isVscode) return { ok: false, error: "Thread actions are available in the app and browser." };
  try {
    const res = await fetch(apiUrl(url), {
      method,
      headers: body === undefined ? undefined : { "Content-Type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const payload = await res.json().catch(() => null);
    if (!res.ok) {
      return { ok: false, error: payload?.error || `Request failed (${res.status})` };
    }
    return { ok: true, data: payload };
  } catch {
    return { ok: false, error: "Could not reach the local server." };
  }
}

/** Rename, pin, settle, or reopen a thread. */
export async function updateThread(
  id: string,
  update: { board?: string; title?: string; pinned?: boolean; settled?: boolean }
): Promise<ThreadMutationResult> {
  const result = await mutateJson(`/api/threads/${encodeURIComponent(id)}`, "PATCH", update);
  return { ok: result.ok, error: result.error, card: result.data?.card };
}

/** Copy a thread (or its prefix up to a message) into a new draft. */
export async function forkThread(
  id: string,
  opts?: { board?: string; eventId?: string; title?: string }
): Promise<ThreadMutationResult> {
  const result = await mutateJson(`/api/threads/${encodeURIComponent(id)}/fork`, "POST", {
    board: opts?.board,
    event_id: opts?.eventId,
    title: opts?.title,
  });
  return {
    ok: result.ok,
    error: result.error,
    threadId: result.data?.thread_id,
  };
}

/** Delete the board card and conversation. Run history remains on disk. */
export async function deleteThread(
  id: string,
  board?: string
): Promise<ThreadMutationResult> {
  const params = board ? `?name=${encodeURIComponent(board)}` : "";
  const result = await mutateJson(
    `/api/threads/${encodeURIComponent(id)}${params}`,
    "DELETE"
  );
  return { ok: result.ok, error: result.error };
}

export async function postThreadMessage(
  id: string,
  text: string,
  opts?: {
    author?: string;
    backend?: string;
    model?: string;
    mode?: "plan_first" | "build";
    board?: string;
    attachments?: any;
  }
): Promise<ThreadEvent | null> {
  const payload: Record<string, any> = {
    text,
    author: opts?.author,
    backend: opts?.backend,
    model: opts?.model,
    mode: opts?.mode,
    board: opts?.board,
  };
  if (opts?.attachments !== undefined) {
    payload.attachments = opts.attachments;
  }
  return postJson(`/api/threads/${encodeURIComponent(id)}/messages`, payload);
}

/** Start a read-only local-agent chat turn. Build work uses startThreadRun. */
export async function startThreadChat(
  id: string,
  body: {
    text: string;
    provider: string;
    model?: string;
    files?: string[];
    board?: string;
    skip_user_event?: boolean;
    attachments?: any;
  }
): Promise<ChatStart | null> {
  return postJson(`/api/threads/${encodeURIComponent(id)}/chat`, body);
}

export async function stopThreadChat(id: string): Promise<boolean> {
  const result = await postJson(`/api/threads/${encodeURIComponent(id)}/chat/stop`, {});
  return Boolean(result?.ok);
}

export async function fetchSessionTranscript(
  sessionId: string,
  lines: number = 50
): Promise<SessionTranscript | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/sessions/${encodeURIComponent(sessionId)}/transcript?lines=${lines}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchTaskDiff(taskId: string): Promise<TaskDiff | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/tasks/${encodeURIComponent(taskId)}/diff`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export function streamThreadUrl(id: string, afterSeq?: number): string {
  const base = apiUrl(`/api/threads/${encodeURIComponent(id)}/stream`);
  if (afterSeq && afterSeq > 0) {
    return `${base}${base.includes("?") ? "&" : "?"}after_seq=${afterSeq}`;
  }
  return base;
}

export async function fetchProject(): Promise<ProjectSnapshot | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/project"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

/**
 * Local projects Bark has opened. Unlike the desktop-only Tauri commands this
 * works in the browser too, so the project picker has one data source.
 */
export async function fetchProjects(): Promise<ProjectListEntry[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/projects"));
    if (!res.ok) return [];
    const data = await res.json();
    return Array.isArray(data.projects) ? data.projects : [];
  } catch {
    return [];
  }
}

export async function onboardProject(): Promise<OnboardResult | null> {
  return postJson("/api/project/onboard", {});
}

export async function initGit(): Promise<{ ok: boolean; already: boolean } | null> {
  return postJson("/api/project/init-git", { confirm: true });
}

export async function fetchHooks(): Promise<ProjectHooksState | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/hooks"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function installHooks(agents?: string[]): Promise<{ ok: boolean; status: ProjectHooksState } | null> {
  return postJson("/api/hooks/install", { agents: agents ?? [] });
}

export async function fetchProviders(refresh = false): Promise<ProviderStatus[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(`/api/providers${refresh ? "?refresh=1" : ""}`);
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function probeProvider(id: string): Promise<ProviderStatus | null> {
  return postJson(`/api/providers/${encodeURIComponent(id)}/probe`, {});
}

const PROVIDER_MODELS_CACHE_TTL_MS = 60_000;
const providerModelsCache = new Map<string, { models: string[]; expiresAt: number }>();
const providerModelsInFlight = new Map<string, Promise<string[]>>();
let providerModelsCacheVersion = 0;

function clearProviderModelsCache(provider?: string): void {
  providerModelsCacheVersion += 1;
  if (provider) {
    providerModelsCache.delete(provider);
    providerModelsInFlight.delete(provider);
  } else {
    providerModelsCache.clear();
    providerModelsInFlight.clear();
  }
}

/**
 * Model ids the local CLI reports. An empty list means the provider accepts a
 * free-form model id; the UI must not invent a default.
 */
export async function fetchProviderModels(id: string): Promise<string[]> {
  if (isVscode) return [];
  const cached = providerModelsCache.get(id);
  if (cached && Date.now() < cached.expiresAt) {
    return [...cached.models];
  }
  const existing = providerModelsInFlight.get(id);
  if (existing) {
    return existing.then((models) => [...models]);
  }
  const versionAtStart = providerModelsCacheVersion;
  const request = (async (): Promise<string[]> => {
    try {
      const res = await fetch(`/api/providers/${encodeURIComponent(id)}/models`);
      if (!res.ok) return [];
      const data = await res.json();
      const models = Array.isArray(data)
        ? data.filter((item): item is string => typeof item === "string")
        : [];
      if (providerModelsCacheVersion === versionAtStart) {
        providerModelsCache.set(id, {
          models,
          expiresAt: Date.now() + PROVIDER_MODELS_CACHE_TTL_MS,
        });
      }
      return models;
    } catch {
      return [];
    } finally {
      if (providerModelsCacheVersion === versionAtStart) {
        providerModelsInFlight.delete(id);
      }
    }
  })();
  providerModelsInFlight.set(id, request);
  return request.then((models) => [...models]);
}

export interface ProviderModelReport {
  id: string;
  name: string;
  available: boolean;
  count: number;
  models: string[];
  source: string;
}

export interface ModelSyncReport {
  success: boolean;
  syncedAt: string;
  autoSync: boolean;
  totalModels: number;
  providers: ProviderModelReport[];
  customModels: Record<string, string[]>;
}

export async function fetchModelSyncStatus(): Promise<ModelSyncReport | null> {
  if (isVscode) return null;
  try {
    const res = await fetch("/api/models/sync-status");
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function syncAllModels(): Promise<ModelSyncReport | null> {
  if (isVscode) return null;
  const report = (await postJson("/api/models/sync", {})) as ModelSyncReport | null;
  if (report) clearProviderModelsCache();
  return report;
}

export async function addCustomModel(provider: string, model: string): Promise<string[] | null> {
  if (isVscode) return null;
  try {
    const res = (await postJson("/api/models/custom", {
      provider,
      model,
      action: "add",
    })) as { ok: boolean; models: string[] } | null;
    if (res?.models) clearProviderModelsCache(provider);
    return res?.models ?? null;
  } catch {
    return null;
  }
}

export async function removeCustomModel(provider: string, model: string): Promise<string[] | null> {
  if (isVscode) return null;
  try {
    const res = (await postJson("/api/models/custom", {
      provider,
      model,
      action: "remove",
    })) as { ok: boolean; models: string[] } | null;
    if (res?.models) clearProviderModelsCache(provider);
    return res?.models ?? null;
  } catch {
    return null;
  }
}

export async function updateModelAutoSync(autoSync: boolean): Promise<boolean> {
  if (isVscode) return autoSync;
  try {
    const res = (await putJson("/api/models/settings", {
      auto_sync: autoSync,
    })) as { ok: boolean; autoSync: boolean } | null;
    return res?.autoSync ?? autoSync;
  } catch {
    return autoSync;
  }
}

export async function fetchThreadRuns(id: string): Promise<RunRecord[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(`/api/threads/${encodeURIComponent(id)}/runs`);
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function fetchRun(id: string): Promise<RunRecord | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(`/api/runs/${encodeURIComponent(id)}`);
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export interface UsageSummary {
  total_tokens: number;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  cache_hit_rate: number;
  input_cost_usd: number;
  output_cost_usd: number;
  cached_cost_usd: number;
  total_cost_usd: number;
  total_runs: number;
  active_providers: number;
  active_models: number;
}

export interface ModelUsage {
  model: string;
  provider: string;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  cache_hit_rate: number;
  cost_usd: number;
  cost_per_million_input: number;
  cost_per_million_output: number;
  runs_count: number;
}

export interface ProviderUsage {
  provider: string;
  label: string;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  cost_usd: number;
  runs_count: number;
  status: string;
}

export interface DailyUsage {
  date: string;
  tokens: number;
  input_tokens: number;
  output_tokens: number;
  cached_input_tokens: number;
  cost_usd: number;
}

export interface UsageWindow {
  /** session | weekly | monthly | credits */
  kind: string;
  label: string;
  used_percent: number;
  resets_at?: string;
  detail?: string;
}

export interface ProviderLimit {
  provider: string;
  label: string;
  /** api (live quota) | local (usage counted by barkcli) | none */
  source: "api" | "local" | "none" | string;
  plan?: string;
  /** ready | sign_in_required | not_installed | not_runnable | blocked */
  status: string;
  windows: UsageWindow[];
  note?: string;
}

export interface UsageData {
  summary: UsageSummary;
  models: ModelUsage[];
  providers: ProviderUsage[];
  daily: DailyUsage[];
  limits: ProviderLimit[];
}

export async function fetchUsage(windowOption?: string): Promise<UsageData> {
  const query = windowOption ? `?window=${encodeURIComponent(windowOption)}` : "";
  try {
    const res = await fetch(`/api/usage${query}`);
    if (!res.ok) throw new Error("Failed to fetch usage");
    return await res.json();
  } catch {
    return {
      summary: {
        total_tokens: 0,
        input_tokens: 0,
        output_tokens: 0,
        cached_input_tokens: 0,
        cache_hit_rate: 0,
        input_cost_usd: 0,
        output_cost_usd: 0,
        cached_cost_usd: 0,
        total_cost_usd: 0,
        total_runs: 0,
        active_providers: 0,
        active_models: 0,
      },
      models: [],
      providers: [],
      daily: [],
      limits: [],
    };
  }
}

export interface ThreadRunRequest {
    provider?: string;
    model?: string;
    role?: string;
    agent_id?: string;
    permission_mode?: string;
    prompt?: string;
    test_cmd?: string;
    skills?: string[];
    parent_run_id?: string;
    plan_event_id?: string;
    board?: string;
}

/** Direct composer starts preserve the server's actionable error message. */
export async function startThreadBuild(threadId: string, payload: ThreadRunRequest): Promise<RunRecord> {
  const { board, ...body } = payload;
  const query = board ? `?name=${encodeURIComponent(board)}` : "";
  const result = await mutateJson(`/api/threads/${encodeURIComponent(threadId)}/runs${query}`, "POST", body);
  if (!result.ok || !result.data?.id) throw new Error(result.error || "The local agent did not start. Your prompt is saved.");
  return result.data;
}

export async function startThreadRun(
  threadId: string,
  payload: ThreadRunRequest
): Promise<RunRecord | null> {
  const { board, ...body } = payload;
  return postJson(`/api/threads/${encodeURIComponent(threadId)}/runs${board ? `?name=${encodeURIComponent(board)}` : ""}`, body);
}

export async function fetchRunDiff(runId: string): Promise<RunDiff | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(`/api/runs/${encodeURIComponent(runId)}/diff`);
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchRunGate(runId: string): Promise<RunGate | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(`/api/runs/${encodeURIComponent(runId)}/gate`);
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

/** Explicit, user-requested checks in the isolated worktree. */
export async function runChecks(runId: string, command?: string): Promise<RunRecord> {
  const response = await fetch(apiUrl(`/api/runs/${encodeURIComponent(runId)}/gate`), {
    method: "POST", headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ command: command?.trim() || undefined }),
  });
  if (!response.ok) {
    const body = await response.json().catch(() => ({}));
    throw new Error(body.error || "Checks could not run. Inspect the worktree and try again.");
  }
  return response.json();
}

export async function fetchRunContext(runId: string): Promise<RunContext | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(`/api/runs/${encodeURIComponent(runId)}/context`);
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function previewContext(payload: {
  card_id: string;
  prompt?: string;
  role?: string;
  provider?: string;
  permission_mode?: string;
  skills?: string[];
  budget_tokens?: number;
}): Promise<ContextPack | null> {
  return postJson("/api/context/preview", payload);
}

// ── Contributions API (Agora-style contribution graph) ──

export async function fetchContributions(): Promise<ContributionAnalysis | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/contributions"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function createContribution(body: {
  title: string;
  kind?: ContributionKind;
  text?: string;
  parent?: string;
  author?: string;
  files?: string[];
}): Promise<RunRecord | null> {
  return postJson("/api/contributions", body);
}

export async function fetchContributionDuplicates(): Promise<
  Array<{ left: string; right: string; shared_files: string[] }>
> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/contributions/duplicates"));
    if (!res.ok) return [];
    const data = (await res.json()) as {
      duplicates?: Array<{ left: string; right: string; shared_files: string[] }>;
    };
    return data.duplicates || [];
  } catch {
    return [];
  }
}

export async function fetchRunAncestry(
  runId: string
): Promise<{ run_id: string; lineage: ContributionNode[]; descendants: ContributionNode[] } | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/runs/${encodeURIComponent(runId)}/ancestry`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function linkRunToParent(runId: string, parentId: string): Promise<any | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/link`, { parent_id: parentId });
}

export async function verifyContribution(
  runId: string,
  verifier: string,
  note?: string
): Promise<any | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/verify`, {
    verifier,
    note,
  });
}


export async function fetchDiscoveredSkills(): Promise<DiscoveredSkill[]> {
  if (isVscode) return [];
  try {
    const res = await fetch("/api/skills/discover");
    if (!res.ok) return [];
    const data = (await res.json()) as { skills?: DiscoveredSkill[] };
    return data.skills || [];
  } catch {
    return [];
  }
}

export async function importDiscoveredSkill(path: string): Promise<{ id: string; path: string } | null> {
  return postJson("/api/skills/discover/import", { path });
}

export async function fetchRemoteSkills(query?: string, category?: string): Promise<RemoteSkill[]> {
  if (isVscode) return [];
  try {
    const params = new URLSearchParams();
    if (query) params.set("q", query);
    if (category) params.set("category", category);
    const res = await fetch(`/api/skills/remote?${params.toString()}`);
    if (!res.ok) return [];
    const data = (await res.json()) as { skills?: RemoteSkill[] };
    return data.skills || [];
  } catch {
    return [];
  }
}

export async function fetchRemoteSkillPreview(id: string): Promise<SkillPreview | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(`/api/skills/remote/${encodeURIComponent(id)}/preview`);
    if (!res.ok) return null;
    const data = (await res.json()) as { preview?: SkillPreview };
    return data.preview || null;
  } catch {
    return null;
  }
}

export async function importRemoteSkill(id: string): Promise<any | null> {
  return postJson("/api/skills/remote/import", { id });
}

export async function fetchToolchain(): Promise<ToolPackage[]> {
  if (isVscode) return [];
  try {
    const res = await fetch("/api/toolchain");
    if (!res.ok) return [];
    const data = (await res.json()) as { packages?: ToolPackage[] };
    return data.packages || [];
  } catch {
    return [];
  }
}

export async function stopRun(runId: string): Promise<RunRecord | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/stop`, {});
}

export async function mergeRun(runId: string, approved: boolean): Promise<any | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/merge`, { approved });
}

export async function stopSession(sessionId: string): Promise<any | null> {
  return postJson(`/api/sessions/${encodeURIComponent(sessionId)}/stop`, {});
}

export async function steerSession(sessionId: string, guidance: string): Promise<any | null> {
  return postJson(`/api/sessions/${encodeURIComponent(sessionId)}/steer`, { guidance });
}

export async function forkSession(sessionId: string): Promise<any | null> {
  return postJson(`/api/sessions/${encodeURIComponent(sessionId)}/fork`, {});
}

export async function raceTask(taskId: string, backendA?: string, backendB?: string): Promise<any | null> {
  return postJson(`/api/tasks/${encodeURIComponent(taskId)}/race`, {
    backend_a: backendA,
    backend_b: backendB,
  });
}

export async function evalSession(sessionId: string): Promise<any | null> {
  return postJson(`/api/sessions/${encodeURIComponent(sessionId)}/eval`, {});
}


// ---------------------------------------------------------------------------
// Product team & orchestra (M3)
// ---------------------------------------------------------------------------

export async function fetchRoles(): Promise<RoleDef[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/roles"));
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function fetchAgentProfiles(): Promise<AgentProfile[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/agents/profiles"));
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function saveAgentProfile(profile: AgentProfile): Promise<AgentProfile | null> {
  return postJson("/api/agents/profiles", profile);
}

export async function hireDefaultTeam(): Promise<AgentProfile[] | null> {
  const data = await postJson("/api/agents/profiles/default", {});
  return data?.profiles ?? null;
}

export async function setProfileStatus(id: string, status: ProfileStatus): Promise<AgentProfile | null> {
  return postJson(`/api/agents/profiles/${encodeURIComponent(id)}/status`, { status });
}

export async function fetchOrchestra(autoDispatch = false): Promise<OrchestraSnapshot | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/orchestra?auto_dispatch=${autoDispatch ? "true" : "false"}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function tickOrchestra(autoDispatch = true): Promise<OrchestraSnapshot | null> {
  return postJson("/api/orchestra/tick", { auto_dispatch: autoDispatch });
}

export async function createOrchestraPlan(cardId: string): Promise<ProductPlan | null> {
  return postJson("/api/orchestra/plans", { card_id: cardId });
}

export async function fetchOrchestraPlan(planId: string): Promise<ProductPlan | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/orchestra/plans/${encodeURIComponent(planId)}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function approveOrchestraPlan(planId: string): Promise<ProductPlan | null> {
  return postJson(`/api/orchestra/plans/${encodeURIComponent(planId)}/approve`, {});
}

export async function dispatchOrchestraPlan(planId: string): Promise<DispatchReport | null> {
  return postJson(`/api/orchestra/plans/${encodeURIComponent(planId)}/dispatch`, {});
}

export async function cancelOrchestraPlan(planId: string): Promise<ProductPlan | null> {
  return postJson(`/api/orchestra/plans/${encodeURIComponent(planId)}/cancel`, {});
}

export async function assignOrchestraTask(
  planId: string,
  taskId: string,
  agentId: string
): Promise<ProductPlan | null> {
  return postJson(
    `/api/orchestra/plans/${encodeURIComponent(planId)}/tasks/${encodeURIComponent(taskId)}/assign`,
    { agent_id: agentId }
  );
}

export async function fetchOrchestraAssignments(
  planId: string,
  taskId: string
): Promise<AssignmentRecommendation[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(
      apiUrl(
        `/api/orchestra/plans/${encodeURIComponent(planId)}/tasks/${encodeURIComponent(taskId)}/assignments`
      )
    );
    if (!res.ok) return [];
    const data = (await res.json()) as { recommendations?: AssignmentRecommendation[] };
    return data.recommendations || [];
  } catch {
    return [];
  }
}

export async function retryOrchestraTask(
  planId: string,
  taskId: string
): Promise<{ plan: ProductPlan; report: DispatchReport } | null> {
  return postJson(
    `/api/orchestra/plans/${encodeURIComponent(planId)}/tasks/${encodeURIComponent(taskId)}/retry`,
    {}
  );
}

export async function answerOrchestraQuestion(
  planId: string,
  questionId: string,
  answer: string
): Promise<ProductPlan | null> {
  return postJson(
    `/api/orchestra/plans/${encodeURIComponent(planId)}/questions/${encodeURIComponent(questionId)}/answer`,
    { answer }
  );
}

export async function approveRun(
  runId: string,
  approved: boolean,
  note?: string,
  merge = false
): Promise<any | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/approve`, { approved, note, merge });
}

export async function answerRun(runId: string, text: string): Promise<any | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/answer`, { text });
}

// ── Settings (server-persisted, applied at execution time) ──

export async function fetchSettings(): Promise<StoredSettings | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/settings"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export interface OllamaProbe {
  ok: boolean;
  endpoint: string;
  models: string[];
  count: number;
  error?: string;
}

/**
 * Ask the local server to probe Ollama.
 *
 * The browser cannot call `127.0.0.1:11434` itself under CORS, and the server
 * uses the same endpoint the agents will, so the result is the truth.
 */
export async function probeOllama(endpoint?: string): Promise<OllamaProbe | null> {
  const result = await postJson("/api/ollama/probe", { endpoint: endpoint || undefined });
  if (!result) return null;
  return {
    ok: Boolean(result.ok),
    endpoint: result.endpoint || "",
    models: Array.isArray(result.models) ? result.models : [],
    count: Number(result.count) || 0,
    error: result.error,
  };
}

async function putJson(url: string, body: any): Promise<any | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(url), {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function saveSettings(settings: StoredSettings): Promise<StoredSettings | null> {
  return putJson("/api/settings", settings);
}

export interface AnswerThreadResponse {
  ok: boolean;
  event?: any;
  resume_text?: string;
  secrets_set?: string[];
}

/**
 * Answer the pending question in a thread. Credentials are written to local
 * settings by the server and never echoed back; the returned `resume_text` is
 * the continuation prompt for the agent.
 */
export async function answerThreadQuestion(
  threadId: string,
  payload: {
    answers?: string[][];
    secrets?: Array<{ key: string; value: string }>;
    question_event_id?: string;
  }
): Promise<AnswerThreadResponse | null> {
  return postJson(`/api/threads/${encodeURIComponent(threadId)}/answer`, payload);
}

// ---------------------------------------------------------------------------
// Review, repository, editor, and ship (M4)
// ---------------------------------------------------------------------------

export async function fetchReview(id: string): Promise<ReviewState | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/reviews/${encodeURIComponent(id)}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

/** The newest receipt for a card (or an exact `rcpt_…` id). */
export async function fetchReceipt(cardId: string): Promise<Receipt | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl(`/api/receipts/${encodeURIComponent(cardId)}`));
    if (!res.ok) return null;
    const body = await res.json();
    return body?.receipt ?? null;
  } catch {
    return null;
  }
}

export async function verifyReceipt(
  id: string
): Promise<ReceiptVerification | null> {
  return postJson(`/api/receipts/${encodeURIComponent(id)}/verify`, {});
}

export async function fetchReviewCount(
  boardName?: string | null,
  all = false,
  allProjects = false
): Promise<number> {
  if (isVscode) return 0;
  try {
    const params = new URLSearchParams();
    if (boardName) params.set("board", boardName);
    if (all) params.set("all", "true");
    if (allProjects) params.set("all_projects", "true");
    const query = params.toString();
    const res = await fetch(
      apiUrl(`/api/review/count${query ? `?${query}` : ""}`)
    );
    if (!res.ok) return 0;
    const body = await res.json();
    return typeof body?.count === "number" ? body.count : 0;
  } catch {
    return 0;
  }
}

export async function fetchReviewQueue(
  boardName?: string | null,
  all = false,
  strict = false,
  allProjects = false
): Promise<{ items: QueueItem[] }> {
  if (isVscode) return { items: [] };
  try {
    const params = new URLSearchParams();
    if (boardName) params.set("board", boardName);
    if (all) params.set("all", "true");
    if (allProjects) params.set("all_projects", "true");
    const query = params.toString();
    const res = await fetch(
      apiUrl(`/api/review/queue${query ? `?${query}` : ""}`)
    );
    if (!res.ok) { if (strict) throw new Error("Could not load review queue"); return { items: [] }; }
    return await res.json();
  } catch (error) {
    if (strict) throw error;
    return { items: [] };
  }
}

export async function markReviewViewed(
  id: string,
  path: string,
  viewed: boolean
): Promise<ReviewState | null> {
  return postJson(`/api/reviews/${encodeURIComponent(id)}/viewed`, { path, viewed });
}

export async function addReviewComment(
  id: string,
  payload: {
    path: string;
    line?: number;
    side?: string;
    body: string;
    run_id?: string;
  }
): Promise<ReviewComment | null> {
  return postJson(`/api/reviews/${encodeURIComponent(id)}/comments`, payload);
}

export async function resolveReviewComment(
  id: string,
  commentId: string,
  resolved: boolean
): Promise<ReviewComment | null> {
  return postJson(
    `/api/reviews/${encodeURIComponent(id)}/comments/${encodeURIComponent(commentId)}/resolve`,
    { resolved }
  );
}

export async function deleteReviewComment(
  id: string,
  commentId: string
): Promise<boolean> {
  if (isVscode) return false;
  try {
    const res = await fetch(
      apiUrl(
        `/api/reviews/${encodeURIComponent(id)}/comments/${encodeURIComponent(commentId)}`
      ),
      { method: "DELETE" }
    );
    return res.ok;
  } catch {
    return false;
  }
}

export async function requestRunChanges(
  runId: string,
  note?: string
): Promise<{ run?: RunRecord; comments?: number } | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/request-changes`, { note });
}

export async function askAboutRun(
  runId: string,
  question: string,
  path?: string,
  line?: number
): Promise<{ run?: RunRecord } | null> {
  return postJson(`/api/runs/${encodeURIComponent(runId)}/ask`, {
    question,
    path,
    line,
  });
}

export async function detectEditors(): Promise<EditorDetection | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/editor/detect"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchRepoTree(
  path = ".",
  depth = 4
): Promise<{ root: string; entries: RepoEntry[] } | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams({ path, depth: String(depth) });
    const res = await fetch(apiUrl(`/api/repo/tree?${params}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchRepoFile(path: string): Promise<RepoFile | null> {
  if (isVscode) return null;
  try {
    const params = new URLSearchParams({ path });
    const res = await fetch(apiUrl(`/api/repo/file?${params}`));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

/** Run a project command in the server's project root. */
export async function runProjectCommand(
  command: string,
  timeoutSecs = 120
): Promise<ExecResult | null> {
  return postJson("/api/exec", { command, timeout_secs: timeoutSecs });
}

export type ExecStreamEvent =
  | { type: "line"; stream: "stdout" | "stderr"; text: string }
  | { type: "exit"; exit_code: number | null; ok: boolean; timed_out: boolean; duration_ms: number };

/**
 * Run a project command and receive its output line by line
 * (`POST /api/exec/stream`, server-sent events). Resolves `false` when the
 * stream could not be opened (callers fall back to `runProjectCommand`).
 */
export async function streamProjectCommand(
  command: string,
  onEvent: (event: ExecStreamEvent) => void,
  timeoutSecs = 120,
  signal?: AbortSignal
): Promise<boolean> {
  if (isVscode) return false;
  let res: Response;
  try {
    res = await fetch(apiUrl("/api/exec/stream"), {
      method: "POST",
      signal,
      headers: { "Content-Type": "application/json", Accept: "text/event-stream" },
      body: JSON.stringify({ command, timeout_secs: timeoutSecs }),
    });
  } catch {
    return false;
  }
  if (!res.ok || !res.body) return false;
  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";
  for (;;) {
    let chunk: ReadableStreamReadResult<Uint8Array>;
    try {
      chunk = await reader.read();
    } catch {
      break; // aborted: the server stops the command when the stream closes
    }
    const { value, done } = chunk;
    if (done) break;
    buffer += decoder.decode(value, { stream: true });
    let cut: number;
    while ((cut = buffer.indexOf("\n\n")) !== -1) {
      const frame = buffer.slice(0, cut);
      buffer = buffer.slice(cut + 2);
      const data = frame
        .split("\n")
        .filter((l) => l.startsWith("data:"))
        .map((l) => l.slice(5).trimStart())
        .join("\n");
      if (!data) continue;
      try {
        onEvent(JSON.parse(data) as ExecStreamEvent);
      } catch {
        /* ignore malformed frames */
      }
    }
  }
  return true;
}

export async function fetchRules(): Promise<Rule[]> {
  if (isVscode) return [];
  const res = await fetch(apiUrl("/api/rules"));
  if (!res.ok) throw new Error(`Could not read rules (${res.status}).`);
  const data = (await res.json()) as { rules?: Rule[] };
  return data.rules || [];
}

export async function createRule(title: string, body: string): Promise<boolean> {
  const result = await postJson("/api/rules", { title, body });
  return Boolean(result?.ok);
}

export async function deleteRule(title: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const res = await fetch(apiUrl(`/api/rules/${encodeURIComponent(title)}`), {
      method: "DELETE",
    });
    return res.ok;
  } catch {
    return false;
  }
}

export async function fetchSchedules(): Promise<ScheduleEntry[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/schedules"));
    if (!res.ok) return [];
    return await res.json();
  } catch {
    return [];
  }
}

export async function createSchedule(body: {
  intent: string;
  every: string;
  backend?: string;
  board?: string;
}): Promise<ScheduleEntry | null> {
  return postJson("/api/schedules", body);
}

export async function deleteSchedule(id: string): Promise<boolean> {
  if (isVscode) return false;
  try {
    const res = await fetch(apiUrl(`/api/schedules/${encodeURIComponent(id)}`), {
      method: "DELETE",
    });
    return res.ok;
  } catch {
    return false;
  }
}

export async function runDueSchedules(): Promise<number> {
  const result = await postJson("/api/schedules-run-due", {});
  return result?.ran ?? 0;
}

export async function fetchGitStatus(): Promise<GitStatus | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/git/status"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchWorkingTreeDiff(): Promise<WorkingTreeDiff | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/git/diff"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function gitCommit(
  message: string,
  paths: string[] = [],
  cardId?: string
): Promise<{ sha: string; message: string; files: string[] } | null> {
  return postJson("/api/git/commit", { message, paths, card_id: cardId });
}

export async function gitPush(
  options: { remote?: string; branch?: string; dryRun?: boolean; confirm?: boolean } = {}
): Promise<any | null> {
  return postJson("/api/git/push", {
    remote: options.remote,
    branch: options.branch,
    dry_run: options.dryRun ?? false,
    confirm: options.confirm ?? false,
  });
}

export async function gitMerge(
  branch: string,
  message?: string,
  confirm = false
): Promise<any | null> {
  return postJson("/api/git/merge", { branch, message, confirm });
}

export async function gitCreatePr(options: {
  title: string;
  body?: string;
  base?: string;
  draft?: boolean;
  dryRun?: boolean;
  confirm?: boolean;
}): Promise<any | null> {
  return postJson("/api/git/pr", {
    title: options.title,
    body: options.body,
    base: options.base,
    draft: options.draft ?? false,
    dry_run: options.dryRun ?? false,
    confirm: options.confirm ?? false,
  });
}

export interface DevServer {
  port: number;
  url: string;
}

/** Local dev servers that are accepting connections right now (`GET /api/dev-servers`). */
export async function fetchDevServers(): Promise<DevServer[]> {
  if (isVscode) return [];
  try {
    const res = await fetch(apiUrl("/api/dev-servers"));
    if (!res.ok) return [];
    const body = await res.json();
    return Array.isArray(body?.servers) ? body.servers : [];
  } catch {
    return [];
  }
}

export async function fetchWorktrees(): Promise<WorktreeInfo[] | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/git/worktrees"));
    if (!res.ok) return null;
    return await res.json();
  } catch {
    return null;
  }
}

export async function fetchPullRequests(state = "all", limit = 30): Promise<PullRequestItem[]> {
  try {
    const q = new URLSearchParams({ state, limit: String(limit) });
    const res = await fetch(apiUrl(`/api/git/pull-requests?${q.toString()}`));
    if (!res.ok) return [];
    const data = (await res.json()) as { pull_requests?: PullRequestItem[] };
    return Array.isArray(data.pull_requests) ? data.pull_requests : [];
  } catch {
    return [];
  }
}

export async function fetchPullRequestDetail(number: number): Promise<PullRequestDetail | null> {
  try {
    const res = await fetch(apiUrl(`/api/git/pull-requests/${number}`));
    if (!res.ok) return null;
    const data = (await res.json()) as { pull_request?: PullRequestDetail };
    return data.pull_request || null;
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// Agent worktrees
// ---------------------------------------------------------------------------

export type WorktreeCategory = "merged" | "stale" | "active" | "unmerged";

export interface ManagedWorktree {
  slug: string;
  path: string;
  branch?: string;
  head_sha?: string;
  /** Lifecycle status (`in_use`, `merged`, `stale`, `untracked`, …). */
  status: string;
  category: WorktreeCategory;
  size_bytes: number;
  age_secs: number;
  registered: boolean;
  exists: boolean;
  merged: boolean;
  dirty: boolean;
  active: boolean;
  removable: boolean;
  /** Why it can be removed, or what blocks it. */
  reason: string;
}

export interface WorktreeInventory {
  base_branch: string;
  entries: ManagedWorktree[];
  total_bytes: number;
  /** Bytes removing every safe candidate would free. */
  reclaimable_bytes: number;
  removable_count: number;
}

export interface WorktreeRemovalOutcome {
  slug: string;
  removed: boolean;
  reclaimed_bytes: number;
  branch_deleted: boolean;
  error?: string;
}

export interface WorktreeCleanupResult {
  dry_run: boolean;
  planned: ManagedWorktree[];
  skipped: ManagedWorktree[];
  outcomes: WorktreeRemovalOutcome[];
  removed_count: number;
  reclaimed_bytes: number;
  inventory: WorktreeInventory;
}

/** Inventory agent worktrees; `null` means the request itself failed. */
export async function fetchWorktreeInventory(): Promise<WorktreeInventory | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/worktrees/inventory"));
    if (!res.ok) return null;
    return (await res.json()) as WorktreeInventory;
  } catch {
    return null;
  }
}

/**
 * Remove the named worktrees (or preview with `dryRun`).
 *
 * The server re-checks every slug, so a stale checkbox in the UI cannot delete
 * a worktree that picked up an active run or new edits in the meantime.
 */
export async function cleanupWorktrees(
  slugs: string[],
  dryRun = false
): Promise<WorktreeCleanupResult | null> {
  if (isVscode) return null;
  try {
    const res = await fetch(apiUrl("/api/worktrees/cleanup"), {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ slugs, dry_run: dryRun }),
    });
    if (!res.ok) return null;
    return (await res.json()) as WorktreeCleanupResult;
  } catch {
    return null;
  }
}
