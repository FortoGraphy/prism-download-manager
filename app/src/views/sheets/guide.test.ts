import { describe, expect, it } from "vitest";
import { diff } from "./GuideSheet";

describe("setup guide", () => {
  it("saves only what changed", () => {
    const before = { general: { language: "", launchAtStartup: false }, appearance: { theme: "dark", hiddenTools: ["a"] }, downloads: { defaultConnections: 8 } };
    const after = { general: { language: "cs", launchAtStartup: false }, appearance: { theme: "dark", hiddenTools: ["a", "b"] }, downloads: { defaultConnections: 8 } };
    expect(diff(before, after)).toEqual({ general: { language: "cs" }, appearance: { hiddenTools: ["a", "b"] } });
    expect(diff(before, structuredClone(before))).toBeUndefined();
  });
});
