import { afterEach, describe, expect, it } from "vitest";
import { formatSpeed, formatZeroSpeed, getSpeedUnit, parseRate, setSpeedUnit, tryParseRate } from "./format";

describe("rate parsing", () => {
  it("parses binary byte units, bare prefixes, and plain numbers as bytes/s", () => {
    expect(tryParseRate("")).toBe(0);
    expect(tryParseRate("0")).toBe(0);
    expect(tryParseRate("500")).toBe(500);
    expect(tryParseRate("500 B/s")).toBe(500);
    expect(tryParseRate("800k")).toBe(800 * 1024);
    expect(tryParseRate("800 KB")).toBe(800 * 1024);
    expect(tryParseRate("5M")).toBe(5 * 1024 ** 2);
    expect(tryParseRate("2.5 MB/s")).toBe(Math.round(2.5 * 1024 ** 2));
    expect(tryParseRate("1 MiB/s")).toBe(1024 ** 2);
    expect(tryParseRate("1G")).toBe(1024 ** 3);
  });

  it("parses decimal bit units (bps, Kbps, Mbps, b, b/s) divided by 8", () => {
    expect(tryParseRate("800 bps")).toBe(100);
    expect(tryParseRate("800 kbps")).toBe(100_000);
    expect(tryParseRate("10 Mbps")).toBe(1_250_000);
    expect(tryParseRate("10 mbps")).toBe(1_250_000);
    expect(tryParseRate("10 Mb")).toBe(1_250_000);
    expect(tryParseRate("10 Mb/s")).toBe(1_250_000);
    expect(tryParseRate("1 Gbps")).toBe(125_000_000);
  });

  it("returns null for invalid inputs while parseRate falls back to 0", () => {
    for (const bad of ["abc", "-5 MB", "10 Mbps/s", "10 ibps", "10 i", "5 TB"]) {
      expect(tryParseRate(bad), bad).toBeNull();
      expect(parseRate(bad), bad).toBe(0);
    }
  });
});

describe("speed formatting units", () => {
  afterEach(() => {
    setSpeedUnit("bytes");
  });

  it("formats speeds in bytes/s and bits/s according to speedUnit", () => {
    setSpeedUnit("bytes");
    expect(getSpeedUnit()).toBe("bytes");
    expect(formatZeroSpeed()).toBe("0 B/s");
    expect(formatSpeed(0)).toBe("—");
    expect(formatSpeed(1024 ** 2)).toBe("1.0 MB/s");

    setSpeedUnit("bits");
    expect(getSpeedUnit()).toBe("bits");
    expect(formatZeroSpeed()).toBe("0 bps");
    expect(formatSpeed(0)).toBe("—");
    expect(formatSpeed(1_250_000)).toBe("10.0 Mbps");
    expect(formatSpeed(125_000)).toBe("1.0 Mbps");
    expect(formatSpeed(100)).toBe("800 bps");
  });
});
