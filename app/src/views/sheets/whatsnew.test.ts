import { describe, expect, it } from "vitest";
import { bringsNews } from "./WhatsNewSheet";

describe("What's new after an update", () => {
  it("opens only when the update brings something it lists", () => {
    expect(bringsNews("1.2.14")).toBe(true);
    expect(bringsNews("1.2.17")).toBe(true);
    // From 1.3.0 to a release of fixes alone: nothing new to show.
    expect(bringsNews("1.3.0")).toBe(false);
  });
});
