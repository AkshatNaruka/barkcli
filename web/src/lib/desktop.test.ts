import { afterEach, describe, expect, it, vi } from "vitest";
import { openProviderLogin } from "./desktop";

describe("desktop IPC bridge", () => {
  afterEach(() => {
    delete (window as unknown as { __TAURI__?: unknown }).__TAURI__;
  });

  it("invokes open_provider_login with only the provider id", async () => {
    const invoke = vi.fn(async () => true);
    (window as unknown as { __TAURI__?: unknown }).__TAURI__ = {
      core: { invoke },
    };

    const opened = await openProviderLogin("codex");

    expect(opened).toBe(true);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("open_provider_login", { provider: "codex" });
  });

  it("returns false outside the desktop shell", async () => {
    expect(await openProviderLogin("codex")).toBe(false);
  });
});
