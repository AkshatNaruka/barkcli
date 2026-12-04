import { describe, expect, it } from "vitest";
import { commandForKey } from "./commands";

const key = (k: string, mods: Partial<KeyboardEventInit> = {}) => new KeyboardEvent("keydown", { key: k, ...mods });

describe("app commands", () => {
  it("quick open is mod+P and the command runner is mod+shift+R", () => {
    expect(commandForKey(key("p", { metaKey: true }))).toBe("quick-open");
    expect(commandForKey(key("r", { metaKey: true, shiftKey: true }))).toBe("command-runner");
  });
});
