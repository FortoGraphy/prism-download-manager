import { describe, expect, it } from "vitest";
import { formatBytes, formatRateInput, formatSpeed, parseRate } from "./format";

describe("speed display units", () => {
  it("uses decimal megabits per second when selected", () => {
    expect(formatSpeed(12_500_000, true)).toBe("100 Mb/s");
    expect(formatSpeed(125_000_000, true)).toBe("1000 Mb/s");
    expect(formatSpeed(1_048_576, true)).toBe("8.4 Mb/s");
    expect(formatSpeed(62_500, true)).toBe("0.5 Mb/s");
    expect(formatSpeed(1, true)).toBe("<0.001 Mb/s");
  });

  it("keeps byte formatting as the default and leaves file sizes alone", () => {
    expect(formatSpeed(1_048_576)).toBe("1.0 MB/s");
    expect(formatBytes(1_048_576)).toBe("1.0 MB");
    expect(formatSpeed(0, false, true)).toBe("0 B/s");
    expect(formatSpeed(0, true, true)).toBe("0 Mb/s");
    expect(formatSpeed(0, true)).toBe("—");
    expect(formatSpeed(undefined, true)).toBe("—");
    expect(formatSpeed(NaN, true)).toBe("—");
  });

  it("round-trips the exact limiter without changing the engine's unit", () => {
    for (const rate of [1, 125, 256 * 1024, 1_048_576, 12_500_000, 125_000_000, 123_456_789]) {
      expect(parseRate(formatRateInput(rate, true))).toBe(rate);
    }
    expect(formatRateInput(0, true)).toBe("");
    expect(parseRate("100 Mb/s")).toBe(12_500_000);
    expect(parseRate("100 MB/s")).toBe(100 * 1024 ** 2);
    expect(parseRate("2M")).toBe(2 * 1024 ** 2);
  });
});
