import { describe, expect, it } from "vitest";
import { bringsNews } from "./WhatsNewSheet";

describe("What's new after an update", () => {
  it("opens only when the update brings something it lists", () => {
    expect(bringsNews("1.2.17")).toBe(true);
    expect(bringsNews("1.3.0")).toBe(true);
    expect(bringsNews("1.3.1")).toBe(true);
    expect(bringsNews("1.3.2")).toBe(true);
    expect(bringsNews("1.3.3")).toBe(true);
    expect(bringsNews("1.3.4")).toBe(true);
    expect(bringsNews("1.3.5")).toBe(true);
    expect(bringsNews("1.4.1")).toBe(true);
    expect(bringsNews("1.4.2")).toBe(true);
    expect(bringsNews("1.4.3")).toBe(true);
    // From 1.4.4 to a release of fixes alone: nothing new to show.
    expect(bringsNews("1.4.4")).toBe(false);
  });
});
