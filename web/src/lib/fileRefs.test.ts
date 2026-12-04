import { describe, expect, it } from "vitest";
import { splitFileRefs } from "./fileRefs";

describe("splitFileRefs", () => {
  it("finds compiler file references and leaves URLs alone", () => {
    const parts = splitFileRefs("error: --> src/main.rs:12:5 and http://example.com:443/x");
    expect(parts.filter((p) => "path" in p).map((p) => p.text)).toEqual(["src/main.rs:12:5"]);
  });

  it("does not scan huge lines (minified bundles)", () => {
    const huge = "a".repeat(200_000);
    const started = performance.now();
    expect(splitFileRefs(huge)).toEqual([{ text: huge }]);
    expect(performance.now() - started).toBeLessThan(50);
  });
});
