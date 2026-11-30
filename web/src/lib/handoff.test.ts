import { describe, expect, it } from "vitest";
import { takeHandoff, writeHandoff } from "./handoff";

describe("cross-project handoff cookie", () => {
  it("writes and consumes a value exactly once", () => {
    writeHandoff("thread", "fix-login-bug");
    expect(takeHandoff("thread")).toBe("fix-login-bug");
    expect(takeHandoff("thread")).toBeNull();
  });

  it("round-trips characters that are special in cookies", () => {
    const pending = JSON.stringify({ text: "fix it & ship; ok?", mode: "build" });
    writeHandoff("pending", pending);
    expect(takeHandoff("pending")).toBe(pending);
  });

  it("leaves large drafts to the hash channel", () => {
    writeHandoff("pending", "x".repeat(3000));
    expect(takeHandoff("pending")).toBeNull();
  });
});
