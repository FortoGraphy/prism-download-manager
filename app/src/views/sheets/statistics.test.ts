import { describe, expect, it } from "vitest";
import { splitList } from "../../components/Controls";
import { byteTicks, dayKey, lastDays, statisticsSites, sumDays } from "./StatisticsSection";

describe("statistics page", () => {
  it("keeps the sites to hide as host names, and turns down an edit with a bad one (PR #380)", () => {
    expect(statisticsSites(["https://user:pass@www.Example.com:8443/file?token=secret", "*.EXAMPLE.com.", "files.example.org"])).toEqual(["example.com", "files.example.org"]);
    expect(statisticsSites(["bücher.example"])).toEqual(["xn--bcher-kva.example"]);
    expect(statisticsSites(["example.org", "bad domain"])).toBeNull();
    expect(statisticsSites(["bad%20domain.com"])).toBeNull();
    expect(statisticsSites(["*"])).toBeNull();
    expect(statisticsSites(["192.168.1.20", "BitTorrent"])).toEqual(["192.168.1.20", "bittorrent"]);
    expect(statisticsSites([])).toEqual([]);
  });

  it("splits a typed list at commas, the Arabic comma and new lines", () => {
    expect(splitList("example.com، files.example.org,cdn.example.net\n  b.example ,, ")).toEqual(["example.com", "files.example.org", "cdn.example.net", "b.example"]);
  });

  it("counts the days on this computer's calendar", () => {
    const now = new Date(2026, 2, 2, 0, 30); // 2 March, just after midnight
    expect(dayKey(now)).toBe("2026-03-02");
    expect(lastDays(3, now)).toEqual(["2026-02-28", "2026-03-01", "2026-03-02"]);
    const days = [
      { key: "2026-02-27", files: 9, bytes: 900 },
      { key: "2026-03-01", files: 2, bytes: 20 },
      { key: "2026-03-02", files: 1, bytes: 5 },
    ];
    expect(sumDays(days, lastDays(1, now))).toEqual({ files: 1, bytes: 5 });
    expect(sumDays(days, lastDays(3, now))).toEqual({ files: 3, bytes: 25 });
  });
  it("puts gridlines on round amounts", () => {
    const GB = 1024 ** 3;
    expect(byteTicks(0)).toEqual([0]);
    expect(byteTicks(3.2 * GB)).toEqual([0, GB, 2 * GB, 3 * GB, 4 * GB]);
    expect(byteTicks(7.5 * GB)).toEqual([0, 2 * GB, 4 * GB, 6 * GB, 8 * GB]);
    expect(byteTicks(700 * 1024 ** 2)).toEqual([0, 200, 400, 600, 800].map((x) => x * 1024 ** 2));
    expect(byteTicks(500)).toEqual([0, 200, 400, 600]);
  });
});
