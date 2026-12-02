import { describe, expect, it } from "vitest";
import type { Settings } from "./types";
import { stepScale, uiZoom } from "./zoom";

const at = (uiScale?: number) => ({ appearance: { uiScale } }) as unknown as Settings;

describe("interface size (#86)", () => {
  it("is 100 % until it's set, and stays in range", () => {
    expect(uiZoom(null)).toBe(1);
    expect(uiZoom(at())).toBe(1);
    expect(uiZoom(at(125))).toBe(1.25);
    expect(uiZoom(at(10))).toBe(0.8);
    expect(uiZoom(at(900))).toBe(2);
    expect(uiZoom(at(Number.NaN))).toBe(1);
  });
  it("steps through the offered sizes", () => {
    expect(stepScale(100, 1)).toBe(110);
    expect(stepScale(110, 1)).toBe(125);
    expect(stepScale(100, -1)).toBe(90);
    expect(stepScale(80, -1)).toBe(80);
    expect(stepScale(200, 1)).toBe(200);
    expect(stepScale(133, 1)).toBe(150);
    expect(stepScale(133, -1)).toBe(125);
    expect(stepScale(175, 0)).toBe(100);
  });
});
