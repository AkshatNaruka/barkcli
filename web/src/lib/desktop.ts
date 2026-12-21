/**
 * The desktop shell (Tauri) injects `window.__TAURI__` because the webview
 * loads the local server over http://127.0.0.1. We deliberately do not add a
 * JS package: the bridge is small, optional, and the browser build must keep
 * working without it.
 */

import type { ProjectSummary } from "./types";
import type { Route } from "./hashnav";

export interface DesktopProject {
  path: string;
  name: string;
}

/**
 * The "No project" scratch workspace. It is a real, empty folder so the server
 * (and therefore thread storage) has somewhere to live without the user
 * having to choose a repository. `switch_project` creates it on demand.
 */
export const SCRATCH_PROJECT_PATH = "~/.barkcli/scratch";

export function isScratchPath(path?: string | null): boolean {
  if (!path) return false;
  return /(?:^|\/)\.barkcli\/scratch\/?$/.test(path) || path === "__scratch__";
}

/** Human display name for a project root (scratch renders as "No project"). */
export function projectDisplayName(name?: string | null, path?: string | null): string {
  if (isScratchPath(path) || isScratchPath(name)) return "No project";
  const trimmed = (name || "").trim();
  // Threads created in-place in the scratch workspace carry the server's
  // internal name; users only ever see “No project”.
  if (trimmed.toLowerCase() === "scratch") return "No project";
  if (trimmed) return trimmed;
  const parts = (path || "").split("/").filter(Boolean);
  return parts[parts.length - 1] || "No project";
}

interface TauriInvoke {
  (command: string, args?: Record<string, unknown>): Promise<unknown>;
}

interface TauriEvent<T> {
  payload: T;
}

interface TauriBridge {
  core?: { invoke?: TauriInvoke };
  event?: {
    listen?: <T>(
      event: string,
      handler: (event: TauriEvent<T>) => void
    ) => Promise<() => void>;
  };
  __TAURI_INTERNALS__?: { invoke?: TauriInvoke };
}

function bridge(): TauriBridge | null {
  if (typeof window === "undefined") return null;
  return (window as unknown as { __TAURI__?: TauriBridge; __TAURI_INTERNALS__?: TauriBridge })
    .__TAURI__ ?? (window as unknown as { __TAURI_INTERNALS__?: TauriBridge }).__TAURI_INTERNALS__ ?? null;
}

export function isDesktop(): boolean {
  return Boolean(bridge());
}

/** Best-effort OS detection for the desktop shell. */
export function platform(): "macos" | "windows" | "linux" | "web" {
  if (typeof navigator === "undefined") return "web";
  const value = navigator.platform.toLowerCase();
  if (value.includes("mac")) return "macos";
  if (value.includes("win")) return "windows";
  if (value.includes("linux")) return "linux";
  return "web";
}

export function isMac(): boolean {
  return platform() === "macos";
}

async function invoke<T>(command: string, args?: Record<string, unknown>): Promise<T | null> {
  const fn = bridge()?.core?.invoke ?? bridge()?.__TAURI_INTERNALS__?.invoke;
  if (!fn) return null;
  try {
    return (await fn(command, args)) as T;
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    console.warn(`[desktop] ${command} failed`, error);
    // Surface failures instead of silently turning every desktop action into a
    // no-op. The shell renders this as a toast with the command that failed.
    window.dispatchEvent(
      new CustomEvent("bark-desktop-error", { detail: { command, message } })
    );
    return null;
  }
}

export async function openProjectDialog(): Promise<DesktopProject | null> {
  return invoke<DesktopProject | null>("open_project_dialog");
}

export async function switchProject(
  path: string,
  target?: Route,
  /** Full hash route to land on, e.g. `#/chat?thread=abc`. */
  routeHash?: string
): Promise<DesktopProject | null> {
  return invoke<DesktopProject | null>("switch_project", {
    path,
    ...(target ? { target } : {}),
    ...(routeHash ? { routeHash, route_hash: routeHash } : {}),
  });
}

export async function currentProject(): Promise<DesktopProject | null> {
  return invoke<DesktopProject | null>("current_project");
}

export async function recentProjects(): Promise<DesktopProject[]> {
  return (await invoke<DesktopProject[]>("recent_projects")) ?? [];
}

export async function projectFavicon(path: string): Promise<string | null> {
  return invoke<string>("project_favicon", { path });
}

export async function savedProjects(): Promise<DesktopProject[]> {
  return (await invoke<DesktopProject[]>("saved_projects")) ?? [];
}

export async function saveProject(path: string): Promise<DesktopProject | null> {
  return invoke<DesktopProject>("save_project", { path });
}

/** Rename a saved project (display name only; the folder is untouched). */
export async function renameProject(path: string, name: string): Promise<DesktopProject | null> {
  return invoke<DesktopProject | null>("rename_project", { path, name });
}

export async function removeSavedProject(path: string): Promise<boolean> {
  const result = await invoke<void>("remove_saved_project", { path });
  return result !== null || true;
}

/**
 * Forget a project for good: it leaves Bark's recent/saved lists and the
 * sidecar registry, so the picker and cross-project surfaces stop offering it.
 * Nothing on disk is deleted.
 */
export async function forgetProject(path: string): Promise<boolean> {
  return (await invoke<boolean>("forget_project", { path })) ?? false;
}

/** App preferences survive the sidecar's per-launch port and project changes. */
export async function loadSidebarLayout(): Promise<unknown> {
  return invoke<unknown>("sidebar_layout_get");
}

export async function saveSidebarLayout(layout: unknown): Promise<void> {
  await invoke<void>("sidebar_layout_set", { layout });
}

export async function projectSummaries(): Promise<ProjectSummary[]> {
  return (await invoke<ProjectSummary[]>("project_summaries")) ?? [];
}

export async function availableProjects(): Promise<DesktopProject[]> {
  return (await invoke<DesktopProject[]>("available_projects")) ?? [];
}

export async function revealProject(path?: string): Promise<boolean> {
  return (await invoke<boolean>("reveal_project", path ? { path } : {})) ?? false;
}

/** Open the official provider login command in a terminal window. */
export async function openProviderLogin(provider: string, command?: string): Promise<boolean> {
  return (await invoke<boolean>("open_provider_login", command ? { provider, command } : { provider })) ?? false;
}

/** Open a native terminal at the project root (or a supplied folder). */
export async function openTerminal(path?: string): Promise<boolean> {
  return (await invoke<boolean>("open_terminal", path ? { path } : {})) ?? false;
}

/** Open the sidecar log in the default log viewer. */
export async function openLogs(): Promise<boolean> {
  return (await invoke<boolean>("open_logs")) ?? false;
}

/** Open an http(s) URL in the user's browser. Falls back to a new tab on the web. */
export async function openExternalUrl(url: string): Promise<boolean> {
  const trimmed = (url || "").trim();
  if (!/^https?:\/\//i.test(trimmed)) return false;
  const opened = await invoke<boolean>("open_external_url", { url: trimmed });
  if (opened) return true;
  try {
    window.open(trimmed, "_blank", "noopener,noreferrer");
    return true;
  } catch {
    return false;
  }
}

/** Post a native macOS notification. No-op outside the desktop shell. */
export async function notify(title: string, body: string): Promise<boolean> {
  return (await invoke<boolean>("notify", { title, body })) ?? false;
}

/** Listen for native menu commands. Returns a cleanup function. */
export async function onMenu(
  handler: (id: string) => void
): Promise<() => void> {
  const listen = bridge()?.event?.listen;
  if (!listen) return () => {};
  try {
    return await listen<string>("bark-menu", (event) => handler(event.payload));
  } catch {
    return () => {};
  }
}
