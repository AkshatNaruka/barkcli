import { isDesktop } from "./desktop";

export const DEMO_STORE_KEY = "barkcli-demo-v3";

/**
 * Lightweight guard that detects static/demo hosting without pulling the full
 * demo API implementation (`./demo.ts`) into non-demo builds.
 */
export function isDemoMode(): boolean {
  // The desktop app has a real server. Never let a stale query string or a
  // local-storage flag turn it into the static showcase.
  if (isDesktop()) return false;
  try {
    const q = new URLSearchParams(window.location.search);
    const flag = q.get("demo");
    if (flag === "1") {
      localStorage.setItem("barkcli-demo", "1");
      return true;
    }
    if (flag === "0") {
      localStorage.removeItem("barkcli-demo");
      return false;
    }
    if (flag === "reset") {
      localStorage.removeItem(DEMO_STORE_KEY);
      location.reload();
      return true;
    }
    if (localStorage.getItem("barkcli-demo") === "1") return true;
    if (window.location.protocol === "file:") return true;
    if (window.location.hostname.endsWith(".github.io")) return true;
  } catch {
    /* non-browser env */
  }
  return false;
}
