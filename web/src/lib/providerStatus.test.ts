import { describe, expect, it } from "vitest";
import { isWorkingProvider, providerBlockReason, workingProviders } from "./providerStatus";
import type { ProviderStatus } from "./types";

function provider(overrides: Partial<ProviderStatus> = {}): ProviderStatus {
  return {
    id: "opencode",
    name: "OpenCode",
    available: true,
    command: "opencode",
    authenticated: true,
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

describe("providerStatus", () => {
  it("trusts the server's selectable flag", () => {
    expect(isWorkingProvider(provider({ selectable: true }))).toBe(true);
    expect(isWorkingProvider(provider({ selectable: false, authenticated: true }))).toBe(false);
  });

  it("requires installed, runnable and authenticated for older payloads", () => {
    expect(isWorkingProvider(provider())).toBe(true);
    expect(isWorkingProvider(provider({ available: false }))).toBe(false);
    expect(isWorkingProvider(provider({ runnable: false }))).toBe(false);
    expect(isWorkingProvider(provider({ authenticated: false }))).toBe(false);
    expect(isWorkingProvider(provider({ authenticated: null }))).toBe(false);
  });

  it("explains each blocked state in plain language", () => {
    expect(providerBlockReason(provider({ selectable: false, blocked_reason: "not_installed" }))).toBe("Not installed");
    expect(providerBlockReason(provider({ selectable: false, blocked_reason: "not_runnable" }))).toBe("Detected, not runnable yet");
    expect(providerBlockReason(provider({ selectable: false, blocked_reason: "sign_in_required" }))).toBe("Sign-in needed");
    expect(providerBlockReason(provider({ selectable: false, blocked_reason: "auth_unknown" }))).toBe("Sign-in not confirmed");
  });

  it("filters providers down to the ones a thread can use", () => {
    const list = [
      provider({ id: "opencode" }),
      provider({ id: "claude-code", authenticated: false }),
      provider({ id: "gemini", available: false }),
    ];
    expect(workingProviders(list).map((item) => item.id)).toEqual(["opencode"]);
  });
});
