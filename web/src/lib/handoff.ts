/**
 * Short-lived handoff values for a project switch.
 *
 * Switching projects starts a new sidecar on a different port. Cookies are
 * scoped by host, not port, so they survive that navigation while
 * sessionStorage (scoped by origin) does not. The values are one-shot and
 * expire quickly so a stale handoff can never reopen an old thread.
 */
const PREFIX = "bark_handoff_";
const MAX_AGE_SECONDS = 90;

export function writeHandoff(key: string, value: string): void {
  try {
    if (value.length > 2000) return; // cookies are small; the hash carries big drafts
    document.cookie = `${PREFIX}${key}=${encodeURIComponent(value)}; path=/; max-age=${MAX_AGE_SECONDS}; SameSite=Lax`;
  } catch {
    /* cookies are optional */
  }
}

export function takeHandoff(key: string): string | null {
  try {
    const name = `${PREFIX}${key}=`;
    const entry = document.cookie
      .split(";")
      .map((part) => part.trim())
      .find((part) => part.startsWith(name));
    if (!entry) return null;
    const value = decodeURIComponent(entry.slice(name.length));
    // Consume immediately: a reload or a second tab must not replay it.
    document.cookie = `${PREFIX}${key}=; path=/; max-age=0`;
    return value || null;
  } catch {
    return null;
  }
}
