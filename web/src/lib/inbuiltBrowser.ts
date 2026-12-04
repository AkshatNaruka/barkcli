/**
 * Inbuilt Browser utilities.
 * Ensures all URLs (external websites and localhost) open seamlessly inside the
 * inbuilt browser surface without redirecting outside to external browsers.
 */

export function normalizeBrowserUrl(input: string): string {
  const trimmed = (input || "").trim();
  if (!trimmed) return "";
  if (/^https?:\/\//i.test(trimmed)) {
    return trimmed;
  }
  // If starts with localhost or an IP address, default to http
  if (/^(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\])/i.test(trimmed)) {
    return `http://${trimmed}`;
  }
  // Otherwise default to https
  return `https://${trimmed}`;
}

export function isLocalhostUrl(url: string): boolean {
  try {
    const parsed = new URL(normalizeBrowserUrl(url));
    const host = parsed.hostname.toLowerCase();
    return (
      host === "localhost" ||
      host === "127.0.0.1" ||
      host === "0.0.0.0" ||
      host === "[::1]" ||
      host.endsWith(".localhost") ||
      host.endsWith(".local")
    );
  } catch {
    return false;
  }
}

/**
 * Returns the destination URL for the inbuilt browser iframe.
 * Localhost URLs load directly to preserve WebSockets, HMR, and speed.
 * Remote external URLs route through the backend proxy (`/api/proxy?url=...`)
 * which strips `X-Frame-Options` and `Content-Security-Policy: frame-ancestors`,
 * allowing any website to display inside the embedded frame.
 */
export function toInbuiltBrowserUrl(url: string): string {
  const normalized = normalizeBrowserUrl(url);
  if (!normalized) return "";
  if (isLocalhostUrl(normalized)) {
    return normalized;
  }
  return `/api/proxy?url=${encodeURIComponent(normalized)}`;
}

/**
 * Dispatches an event to open a URL in the inbuilt browser without leaving the app.
 */
export function openInbuiltBrowser(url: string): void {
  if (typeof window === "undefined") return;
  const normalized = normalizeBrowserUrl(url);
  window.dispatchEvent(
    new CustomEvent("bark-open-browser", {
      detail: { url: normalized },
    })
  );
}

/**
 * iframe `sandbox` for a browser URL. Proxied external pages are served from
 * Bark's own origin, so they never get `allow-same-origin`: without it they
 * run in an opaque origin and cannot call `/api/*` or read Bark's storage.
 * Local dev servers load directly on their own origin and keep it (HMR,
 * cookies, local storage).
 */
export function browserSandbox(url: string): string {
  return isLocalhostUrl(url)
    ? "allow-scripts allow-forms allow-same-origin allow-popups"
    : "allow-scripts allow-forms allow-popups";
}

/** Ports offered on the browser start page (detected servers are listed first). */
export const BROWSER_PRESETS = [
  "http://localhost:5173",
  "http://localhost:3000",
  "http://localhost:8080",
  "http://localhost:4321",
];

/** Back/forward history of the inbuilt browser (a plain value; see useBrowserHistory). */
export interface BrowserHistory {
  entries: string[];
  index: number;
}

export function emptyHistory(): BrowserHistory {
  return { entries: [], index: -1 };
}

/** Visit `url`: drops forward entries; re-entering the current URL is a no-op. */
export function historyPush(h: BrowserHistory, url: string): BrowserHistory {
  if (h.entries[h.index] === url) return h;
  const entries = [...h.entries.slice(0, h.index + 1), url];
  return { entries, index: entries.length - 1 };
}

export function historyBack(h: BrowserHistory): BrowserHistory {
  return h.index > 0 ? { ...h, index: h.index - 1 } : h;
}

export function historyForward(h: BrowserHistory): BrowserHistory {
  return h.index < h.entries.length - 1 ? { ...h, index: h.index + 1 } : h;
}
