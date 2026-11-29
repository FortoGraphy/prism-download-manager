import { describe, expect, it } from "vitest";
import { accentVars, contrast, hexToRgb, hsvToRgb, inkOn, parseHex, rgbToHex, rgbToHsv } from "./color";

describe("custom accent colours", () => {
  it("reads the colour codes people type", () => {
    expect(parseHex("#0000FE")).toBe("#0000fe");
    expect(parseHex("abc")).toBe("#aabbcc");
    expect(parseHex(" #12ab9F ")).toBe("#12ab9f");
    expect(parseHex("#12345")).toBeNull();
    expect(parseHex("red")).toBeNull();
    expect(parseHex(undefined)).toBeNull();
  });

  it("goes from the picker's HSV to RGB and back", () => {
    for (const hex of ["#0000fe", "#6461f2", "#2fc489", "#ffffff", "#000000", "#7f7f7f"]) {
      const [h, s, v] = rgbToHsv(hexToRgb(hex));
      expect(rgbToHex(hsvToRgb(h, s, v))).toBe(hex);
    }
    expect(rgbToHex(hsvToRgb(0, 1, 1))).toBe("#ff0000");
    expect(rgbToHex(hsvToRgb(120, 1, 1))).toBe("#00ff00");
  });

  it("keeps accent text readable and fills visible on both themes", () => {
    for (const hex of ["#0000fe", "#000000", "#ffffff", "#ffee00", "#6461f2", "#808080"]) {
      const dark = accentVars(hex, "dark");
      const light = accentVars(hex, "light");
      expect(contrast(hexToRgb(dark["--accent"]!), hexToRgb("#14151c"))).toBeGreaterThanOrEqual(4.5);
      expect(contrast(hexToRgb(light["--accent"]!), hexToRgb("#ffffff"))).toBeGreaterThanOrEqual(4.5);
      expect(contrast(hexToRgb(dark["--accent-solid"]!), hexToRgb("#0d0e13"))).toBeGreaterThanOrEqual(2);
      expect(contrast(hexToRgb(light["--accent-solid"]!), hexToRgb("#fbfbfd"))).toBeGreaterThanOrEqual(2);
      for (const vars of [dark, light]) {
        expect(vars["--accent-rgb"]).toMatch(/^\d{1,3} \d{1,3} \d{1,3}$/);
        expect(contrast(hexToRgb(vars["--accent-contrast"]!), hexToRgb(vars["--accent-solid"]!))).toBeGreaterThanOrEqual(3);
      }
    }
  });

  it("leaves a colour that already works as it is", () => {
    expect(accentVars("#6461f2", "light")["--accent-solid"]).toBe("#6461f2");
    expect(accentVars("#2fc489", "dark")["--accent-solid"]).toBe("#2fc489");
  });

  it("writes on a fill in black or white, whichever reads better", () => {
    expect(inkOn("#ffee00")).toBe("#111318");
    expect(inkOn("#0000fe")).toBe("#ffffff");
  });
});
