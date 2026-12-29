import { describe, expect, it } from "vitest";
import { toggleRange } from "./selection";

const ids = ["a", "b", "c", "d", "e"];
const picked = (s: Set<string>) => ids.filter((x) => s.has(x)).join("");

describe("picking rows with Shift (#537)", () => {
  it("a plain click changes one row", () => {
    expect(picked(toggleRange(ids, new Set(ids), "c", null))).toBe("abde");
    expect(picked(toggleRange(ids, new Set(["a"]), "c", null))).toBe("ac");
  });
  it("Shift takes everything between, both ways, to the state of the row clicked", () => {
    expect(picked(toggleRange(ids, new Set(["b"]), "d", "b"))).toBe("bcd");
    expect(picked(toggleRange(ids, new Set(["d"]), "b", "d"))).toBe("bcd");
    expect(picked(toggleRange(ids, new Set(["a", "c", "d", "e"]), "d", "b"))).toBe("ae");
  });
  it("a row clicked before that isn't there any more changes nothing else", () => {
    expect(picked(toggleRange(ids, new Set(), "c", "gone"))).toBe("c");
  });
});
