import { describe, expect, it } from "vitest";
import {
  BROWSER_PRESETS,
  browserSandbox,
  emptyHistory,
  historyBack,
  historyForward,
  historyPush,
  isLocalhostUrl,
  normalizeBrowserUrl,
  toInbuiltBrowserUrl,
} from "./inbuiltBrowser";

describe("inbuiltBrowser", () => {
  it("normalizes URLs correctly", () => {
    expect(normalizeBrowserUrl("localhost:3000")).toBe("http://localhost:3000");
    expect(normalizeBrowserUrl("127.0.0.1:5173/test")).toBe("http://127.0.0.1:5173/test");
    expect(normalizeBrowserUrl("github.com/org/repo")).toBe("https://github.com/org/repo");
    expect(normalizeBrowserUrl("https://example.com")).toBe("https://example.com");
  });

  it("identifies localhost URLs", () => {
    expect(isLocalhostUrl("http://localhost:5173")).toBe(true);
    expect(isLocalhostUrl("http://127.0.0.1:8080")).toBe(true);
    expect(isLocalhostUrl("http://0.0.0.0:3000")).toBe(true);
    expect(isLocalhostUrl("https://github.com")).toBe(false);
    expect(isLocalhostUrl("https://google.com")).toBe(false);
  });

  it("routes external URLs through proxy and localhost directly", () => {
    expect(toInbuiltBrowserUrl("http://localhost:5173")).toBe("http://localhost:5173");
    expect(toInbuiltBrowserUrl("http://127.0.0.1:3000/app")).toBe("http://127.0.0.1:3000/app");
    expect(toInbuiltBrowserUrl("https://github.com/org/repo")).toBe(
      "/api/proxy?url=https%3A%2F%2Fgithub.com%2Forg%2Frepo"
    );
    expect(toInbuiltBrowserUrl("google.com")).toBe(
      "/api/proxy?url=https%3A%2F%2Fgoogle.com"
    );
  });

  it("proxied external pages never get Bark's origin (security)", () => {
    // External pages are served from Bark's own origin via /api/proxy; with
    // allow-same-origin they could call /api/exec or read the token.
    expect(browserSandbox("https://example.com")).not.toContain("allow-same-origin");
    expect(browserSandbox("example.com/path")).not.toContain("allow-same-origin");
    expect(browserSandbox("https://example.com")).toContain("allow-scripts");
    // Local dev servers load directly on their own origin; keep it so HMR works.
    expect(browserSandbox("http://localhost:5173")).toContain("allow-same-origin");
  });

  it("back and forward walk history", () => {
    let h = emptyHistory();
    h = historyPush(h, "http://localhost:5173");
    h = historyPush(h, "https://example.com");
    h = historyPush(h, "https://example.com/docs");
    expect(h.entries[h.index]).toBe("https://example.com/docs");
    h = historyBack(h);
    h = historyBack(h);
    expect(h.entries[h.index]).toBe("http://localhost:5173");
    expect(historyBack(h)).toBe(h); // nothing further back
    h = historyForward(h);
    expect(h.entries[h.index]).toBe("https://example.com");
    // Navigating after going back drops the forward entries.
    h = historyPush(h, "https://other.dev");
    expect(h.entries).toEqual(["http://localhost:5173", "https://example.com", "https://other.dev"]);
    expect(historyForward(h)).toBe(h);
    // Re-entering the current URL does not add a duplicate entry.
    expect(historyPush(h, "https://other.dev").entries.length).toBe(3);
  });

  it("presets include 8080", () => {
    expect(BROWSER_PRESETS).toContain("http://localhost:8080");
    expect(BROWSER_PRESETS).toContain("http://localhost:5173");
  });
});
