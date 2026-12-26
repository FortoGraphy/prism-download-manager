import { describe, expect, it } from "vitest";
import type { DownloadItem, Progress } from "../../lib/types";
import { queueDistance } from "../../lib/present";
import { sortQueueFiles } from "./SchedulerSheet";

// Vitest stubs CSS imports, so read the stylesheet from disk (the app has no Node typings).
declare const process: { getBuiltinModule(id: "node:fs"): { readFileSync(path: URL, encoding: "utf8"): string } };
const sheets = process.getBuiltinModule("node:fs").readFileSync(new URL("../../styles/sheets.css", import.meta.url), "utf8");

const file = (id: string, fileName: string, size: number | null, status: DownloadItem["status"]) =>
  ({ id, fileName, size, status, trashed: false, position: 0 }) as DownloadItem;

describe("a queue's files", () => {
  it("scroll instead of being cut off after the ones that fit (#397)", () => {
    // The tab scrolls…
    expect(sheets).toMatch(/\.qbody\s*\{[^}]*overflow-y:\s*auto/);
    // …because the list keeps its full height: as a grid item with `overflow: hidden` it was
    // squeezed into the tab, and files past the 11th or so could not be reached.
    expect(sheets).toMatch(/\.qbody--files\s*\{[^}]*grid-auto-rows:\s*max-content/);
  });

  it("move as many places as the whole queue has between them, also past hidden files", () => {
    const at = (id: string, position: number, more: Partial<DownloadItem> = {}) => ({ id, position, queueId: "q", trashed: false, ...more }) as DownloadItem;
    const items = [at("d", 4), at("a", 1), at("b", 2), at("x", 2, { queueId: "other" }), at("gone", 3, { trashed: true }), at("c", 3)];
    expect(queueDistance(items, "a", "d")).toBe(3);
    expect(queueDistance(items, "d", "b")).toBe(-2);
    expect(queueDistance(items, "a", "x")).toBe(0);
    expect(queueDistance(items, "nobody", "a")).toBe(0);
    expect(queueDistance([at("a", 1, { queueId: null }), at("b", 2, { queueId: null })], "a", "b")).toBe(0);
  });

  it("sorts by position, name, status, and size while keeping 1-based queue order", () => {
    const items = [
      file("a", "zebra.zip", 100, "paused"),
      file("b", "alpha.iso", 500, "completed"),
      file("c", "middle.pdf", null, "queued"),
    ];
    const progress: Record<string, Progress> = {
      a: { id: "a", status: "downloading", downloaded: 10, size: 100, speed: 5, connections: 2 },
    };

    expect(sortQueueFiles(items, progress, { key: "pos", dir: 1 }).map((r) => [r.item.id, r.order])).toEqual([
      ["a", 1],
      ["b", 2],
      ["c", 3],
    ]);
    expect(sortQueueFiles(items, progress, { key: "pos", dir: -1 }).map((r) => [r.item.id, r.order])).toEqual([
      ["c", 3],
      ["b", 2],
      ["a", 1],
    ]);
    expect(sortQueueFiles(items, progress, { key: "name", dir: 1 }).map((r) => [r.item.id, r.order])).toEqual([
      ["b", 2],
      ["c", 3],
      ["a", 1],
    ]);
    expect(sortQueueFiles(items, progress, { key: "size", dir: -1 }).map((r) => r.item.id)).toEqual(["b", "a", "c"]);
    // Uses live status from progress (`a` is downloading, not paused).
    expect(sortQueueFiles(items, progress, { key: "status", dir: 1 }).map((r) => r.item.id)).toEqual(["b", "a", "c"]);
  });
});
