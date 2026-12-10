import { describe, expect, it } from "vitest";
import { constrainSidebarWidth, DEFAULT_SIDEBAR_WIDTH, sidebarWidthLimits } from "./sidebarWidth";

describe("sidebar width", () => {
  it("preserves the original width and ordinary saved preferences", () => {
    expect(constrainSidebarWidth(DEFAULT_SIDEBAR_WIDTH, 760)).toBe(228);
    expect(constrainSidebarWidth(320, 1280)).toBe(320);
  });

  it("bounds stored preferences to usable navigation sizes", () => {
    expect(constrainSidebarWidth(-10000)).toBe(180);
    expect(constrainSidebarWidth(10000)).toBe(420);
  });

  it("reserves the download list and gutters at the native minimum window width", () => {
    const limits = sidebarWidthLimits(760);
    expect(limits).toEqual({ min: 180, max: 256 });
    expect(constrainSidebarWidth(420, 760)).toBe(256);
    expect(760 - limits.max - 24).toBe(480);
  });

  it.each([600, 400, 200, 24, 0])("keeps valid bounds inside a %ipx viewport", (viewport) => {
    const { min, max } = sidebarWidthLimits(viewport);
    const available = Math.max(0, viewport - 24);
    expect(min).toBeGreaterThanOrEqual(0);
    expect(max).toBeGreaterThanOrEqual(min);
    expect(max).toBeLessThanOrEqual(available);
    expect(constrainSidebarWidth(420, viewport)).toBe(max);
    expect(constrainSidebarWidth(-100, viewport)).toBe(min);
  });

  it("restores a preferred width when a temporarily narrow window grows", () => {
    const preferredWidth = 380;
    expect(constrainSidebarWidth(preferredWidth, 760)).toBe(256);
    expect(constrainSidebarWidth(preferredWidth, 1280)).toBe(preferredWidth);
  });

  it.each([NaN, Infinity, -Infinity, undefined, null, "300", {}])("falls back for an invalid saved value (%j)", (saved) => {
    expect(constrainSidebarWidth(saved as number, 760)).toBe(228);
  });

  it("uses whole CSS pixels for fractional drag positions", () => {
    expect(constrainSidebarWidth(228.49, 1280)).toBe(228);
    expect(constrainSidebarWidth(228.5, 1280)).toBe(229);
  });
});
