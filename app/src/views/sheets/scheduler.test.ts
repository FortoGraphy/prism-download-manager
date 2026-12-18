import { describe, expect, it } from "vitest";

// Vitest stubs CSS imports, so read the stylesheet from disk (the app has no Node typings).
declare const process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
const sheets = process.getBuiltinModule("node:fs").readFileSync(new URL("../../styles/sheets.css", import.meta.url), "utf8");

describe("a queue's files", () => {
  it("scroll instead of being cut off after the ones that fit (#397)", () => {
    // The tab scrolls…
    expect(sheets).toMatch(/\.qbody\s*\{[^}]*overflow-y:\s*auto/);
    // …because the list keeps its full height: as a grid item with `overflow: hidden` it was
    // squeezed into the tab, and files past the 11th or so could not be reached.
    expect(sheets).toMatch(/\.qbody--files\s*\{[^}]*grid-auto-rows:\s*max-content/);
  });
});
