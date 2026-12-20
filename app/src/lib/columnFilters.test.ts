import { afterEach, describe, expect, it } from "vitest";
import {
  activeFilterKeys,
  type ColumnFilters,
  describeColumnFilter,
  hasColumnFilters,
  matchesColumnFilters,
  sanitizeColumnFilters,
} from "./columnFilters";
import { setCalendar, setLanguage } from "./i18n";
import type { AppState } from "./store";
import type { Category, DownloadItem, Progress } from "./types";
import { listIds } from "../views/useListing";

const MB = 1024 * 1024;
const GB = 1024 * MB;

function makeItem(overrides: Partial<DownloadItem> = {}): DownloadItem {
  return {
    id: "1",
    kind: "http",
    url: "https://example.com/file.zip",
    fileName: "archive.zip",
    saveDir: "C:\\Downloads",
    category: "compressed",
    size: 50 * MB,
    downloaded: 25 * MB,
    status: "downloading",
    error: null,
    connections: 4,
    speedLimit: 0,
    mirrors: [],
    description: "",
    addedAt: new Date(2026, 11, 18, 12, 0).getTime(),
    lastTryAt: new Date(2026, 11, 19, 9, 0).getTime(),
    finishedAt: null,
    position: 0,
    trashed: false,
    ...overrides,
  };
}

function makeProgress(overrides: Partial<Progress> = {}): Progress {
  return {
    id: "1",
    status: "downloading",
    downloaded: 25 * MB,
    size: 50 * MB,
    speed: 2 * MB,
    etaSecs: 120,
    connections: 4,
    ...overrides,
  };
}

const NOW = new Date(2026, 11, 20, 10, 0).getTime();

describe("columnFilters", () => {
  afterEach(() => {
    setLanguage("en");
    setCalendar("jalali");
  });

  it("matches name substring and extension filters", () => {
    const zip = makeItem({ fileName: "backup-2026.zip" });
    const mp4 = makeItem({ fileName: "movie.mp4" });
    expect(matchesColumnFilters(zip, null, { name: "backup" }, NOW)).toBe(true);
    expect(matchesColumnFilters(mp4, null, { name: "backup" }, NOW)).toBe(false);
    expect(matchesColumnFilters(zip, null, { name: ".zip" }, NOW)).toBe(true);
    expect(matchesColumnFilters(mp4, null, { name: ".zip" }, NOW)).toBe(false);
  });

  it("matches size buckets including unknown size", () => {
    const small = makeItem({ size: 2 * MB });
    const med = makeItem({ size: 50 * MB });
    const large = makeItem({ size: 500 * MB });
    const huge = makeItem({ size: 2 * GB });
    const unk = makeItem({ size: null });
    expect(matchesColumnFilters(small, null, { size: ["lt10m"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(med, null, { size: ["10m_100m"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(large, null, { size: ["100m_1g"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(huge, null, { size: ["gt1g"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(unk, null, { size: ["unknown"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(med, null, { size: ["lt10m", "10m_100m"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(huge, null, { size: ["lt10m", "10m_100m"] }, NOW)).toBe(false);
  });

  it("matches live status, progress, speed, and ETA from progress snapshots", () => {
    const item = makeItem({ status: "queued", downloaded: 0, size: 100 * MB });
    const prog = makeProgress({ status: "downloading", downloaded: 75 * MB, size: 100 * MB, speed: 5 * MB, etaSecs: 30 });
    expect(matchesColumnFilters(item, prog, { status: ["downloading"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, prog, { status: ["queued"] }, NOW)).toBe(false);
    expect(matchesColumnFilters(item, prog, { progress: ["50_99"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, prog, { speed: ["1m_10m"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, prog, { eta: ["lt1m"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, null, { speed: ["idle"], eta: ["unknown"] }, NOW)).toBe(true);
  });

  it("matches added and lastTry date presets and custom ISO ranges", () => {
    const today = makeItem({ addedAt: new Date(2026, 11, 20, 8, 0).getTime(), lastTryAt: null });
    const weekAgo = makeItem({ addedAt: new Date(2026, 11, 15, 12, 0).getTime() });
    const old = makeItem({ addedAt: new Date(2026, 9, 1, 12, 0).getTime() });
    expect(matchesColumnFilters(today, null, { added: { preset: "today" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(weekAgo, null, { added: { preset: "today" } }, NOW)).toBe(false);
    expect(matchesColumnFilters(weekAgo, null, { added: { preset: "7d" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(old, null, { added: { preset: "30d" } }, NOW)).toBe(false);
    expect(matchesColumnFilters(today, null, { lastTry: { preset: "never" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(weekAgo, null, { added: { from: "2026-12-10", to: "2026-12-18" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(old, null, { added: { from: "2026-12-10", to: "2026-12-18" } }, NOW)).toBe(false);
  });

  it("matches saveDir, category, and description modes", () => {
    const item = makeItem({ saveDir: "C:\\Videos", category: "video", description: "Release trailer" });
    expect(matchesColumnFilters(item, null, { saveDir: ["C:\\Videos"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, null, { saveDir: ["C:\\Music"] }, NOW)).toBe(false);
    expect(matchesColumnFilters(item, null, { category: ["video", "music"] }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, null, { description: { mode: "nonempty" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, null, { description: { mode: "empty" } }, NOW)).toBe(false);
    expect(matchesColumnFilters(item, null, { description: { text: "trailer" } }, NOW)).toBe(true);
    expect(matchesColumnFilters(item, null, { description: { text: "invoice" } }, NOW)).toBe(false);
  });

  it("combines multiple columns with AND and tracks active keys", () => {
    const filters: ColumnFilters = { category: ["video"], size: ["gt1g"], name: ".mkv" };
    expect(hasColumnFilters(filters)).toBe(true);
    expect(activeFilterKeys(filters)).toEqual(["name", "size", "category"]);
    expect(matchesColumnFilters(makeItem({ fileName: "a.mkv", category: "video", size: 2 * GB }), null, filters, NOW)).toBe(true);
    expect(matchesColumnFilters(makeItem({ fileName: "a.mkv", category: "video", size: 2 * MB }), null, filters, NOW)).toBe(false);
    expect(hasColumnFilters({})).toBe(false);
  });

  it("sanitizes invalid localStorage payloads safely", () => {
    const clean = sanitizeColumnFilters({
      name: "  .zip ",
      size: ["lt10m", "bogus", 123],
      status: ["invalid"],
      added: { from: "not-a-date", to: "2026-12-20" },
      description: { mode: "any", text: "   " },
    });
    expect(clean).toEqual({
      name: "  .zip ",
      size: ["lt10m"],
      added: { to: "2026-12-20" },
    });
    expect(sanitizeColumnFilters(null)).toEqual({});
    expect(sanitizeColumnFilters([])).toEqual({});
  });

  it("describes active filters including Jalali dates in Persian mode", () => {
    const cats: Category[] = [{ id: "video", name: "Video", icon: "video", extensions: [], saveDir: "", builtin: true, position: 0 }];
    expect(describeColumnFilter("category", { category: ["video"] }, cats)).toBe("Video");
    expect(describeColumnFilter("category", { category: ["video", "music"] }, cats)).toBe("2 selected");

    setLanguage("fa");
    setCalendar("jalali");
    expect(describeColumnFilter("added", { added: { from: "2026-10-15", to: "2026-10-20" } }, cats)).toBe("1405/07/23 – 1405/07/28");
  });

  it("filters listIds when enabled and ignores column filters when disabled", () => {
    const items = {
      a: makeItem({ id: "a", fileName: "a.zip", size: 5 * MB }),
      b: makeItem({ id: "b", fileName: "b.iso", size: 2 * GB }),
    };
    const state = {
      items,
      progress: {},
      view: { kind: "all" },
      search: "",
      sort: { key: "name", dir: 1 },
      missing: {},
    } as unknown as AppState;
    expect(listIds(state, "all", { size: ["gt1g"] }, true)).toEqual(["b"]);
    expect(listIds(state, "all", { size: ["gt1g"] }, false)).toEqual(["a", "b"]);
  });
});
