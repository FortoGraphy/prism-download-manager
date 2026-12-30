import { describe, expect, it } from "vitest";
import { fitColumns, gridTemplate, minRowWidth, moveColumn, resizeEdge, resolveColumns, toggleColumn } from "./columns";
import { bytesToBase64, categoryForFiles, connectionsUnknown, extractUrls, fileVisual, isTorrentLink, looksLikeUrl, matchesFilter, middleTruncate, progressOf, sourcePageOf, statusView, toggledSpeedLimit } from "./present";
import { Ring, smoothPath } from "./ring";
import { hexDecode, hexEncode, parseRoute } from "./route";
import { clickSelect, dragSelect, moveSelect } from "./selection";
import { buildTree, nodeState } from "./tree";
import type { DownloadItem, SegmentInfo } from "./types";

const item = (over: Partial<DownloadItem> = {}): DownloadItem => ({
  id: "a",
  kind: "http",
  url: "https://example.com/file.zip",
  fileName: "file.zip",
  saveDir: "C:\\Downloads",
  size: 1000,
  downloaded: 250,
  status: "downloading",
  category: "compressed",
  description: "",
  addedAt: 0,
  connections: 8,
  speedLimit: 0,
  trashed: false,
  position: 0,
  mirrors: [],
  ...over,
});

describe("sourcePageOf", () => {
  const referer = "https://player.example/";
  it("prefers the complete source over the player's referrer", () => {
    const sourcePage = "https://publisher.example/posts/42?video=2#player";
    expect(sourcePageOf(item({ referer, request: { sourcePage } }))).toBe(sourcePage);
  });
  it("falls back for older records and invalid source pages", () => {
    expect(sourcePageOf(item({ referer }))).toBe(referer);
    expect(sourcePageOf(item({ referer, request: { sourcePage: "javascript:alert(1)" } }))).toBe(referer);
    expect(sourcePageOf(item({ referer, request: { sourcePage: "https://me:secret@publisher.example/" } }))).toBe(referer);
  });
  it("does not offer the file itself as a page", () => {
    const url = "https://example.com/file.zip";
    expect(sourcePageOf(item({ url, referer: url, request: { sourcePage: url } }))).toBeUndefined();
  });
});

describe("connectionsUnknown", () => {
  it("only for a running video whose connections nobody reports (#484)", () => {
    const seg = { start: 0, end: 10, pos: 5, state: "active", speed: 1 } as SegmentInfo;
    expect(connectionsUnknown("video", "downloading", [])).toBe(true);
    expect(connectionsUnknown("video", "downloading", [seg])).toBe(false);
    expect(connectionsUnknown("video", "downloading", undefined)).toBe(false);
    expect(connectionsUnknown("video", "paused", [])).toBe(false);
    expect(connectionsUnknown("http", "downloading", [])).toBe(false);
  });
});

describe("route", () => {
  it("parses hash routes", () => {
    expect(parseRoute("")).toEqual({ name: "main" });
    expect(parseRoute("#/")).toEqual({ name: "main" });
    expect(parseRoute("#/capture/cap7")).toEqual({ name: "capture", id: "cap7" });
    expect(parseRoute("#/details/abc")).toEqual({ name: "details", id: "abc" });
    expect(parseRoute("#/mini")).toEqual({ name: "mini" });
    expect(parseRoute("#/capture")).toEqual({ name: "main" });
    expect(parseRoute("#/unknown/x")).toEqual({ name: "main" });
  });
  it("decodes Rust's hex-encoded torrent argument (UTF-8 safe)", () => {
    const src = "C:\\Users\\jöhn\\ubuntu.torrent";
    expect(hexDecode(hexEncode(src))).toBe(src);
    expect(parseRoute(`#/torrent/${hexEncode("magnet:?xt=urn:btih:abc")}`)).toEqual({ name: "torrent", source: "magnet:?xt=urn:btih:abc" });
    expect(hexDecode("not-hex")).toBe("not-hex");
  });
  it("opens the model window with a name or link, or empty to search", () => {
    expect(parseRoute(`#/model/${hexEncode("https://huggingface.co/Qwen/Qwen3-8B")}`)).toEqual({ name: "model", source: "https://huggingface.co/Qwen/Qwen3-8B" });
    expect(parseRoute("#/model")).toEqual({ name: "model", source: "" });
  });
});

describe("selection", () => {
  const order = ["a", "b", "c", "d", "e"];
  it("click / ctrl / shift", () => {
    let s = clickSelect(order, { selection: [], anchor: null }, "b");
    expect(s).toEqual({ selection: ["b"], anchor: "b" });
    s = clickSelect(order, s, "d", { shift: true });
    expect(s.selection).toEqual(["b", "c", "d"]);
    s = clickSelect(order, s, "c", { ctrl: true });
    expect(s.selection).toEqual(["b", "d"]);
    s = clickSelect(order, { selection: ["a"], anchor: "a" }, "e", { shift: true, ctrl: true });
    expect(s.selection).toEqual(["a", "b", "c", "d", "e"]);
  });
  it("keyboard moves and extends", () => {
    let s = moveSelect(order, { selection: [], anchor: null }, "down");
    expect(s.selection).toEqual(["a"]);
    s = moveSelect(order, s, "down", true);
    expect(s.selection).toEqual(["a", "b"]);
    s = moveSelect(order, s, "end");
    expect(s.selection).toEqual(["e"]);
    s = moveSelect(order, s, "pageUp", false, 3);
    expect(s.selection).toEqual(["b"]);
    expect(moveSelect([], s, "down")).toEqual({ selection: [], anchor: null });
  });
  it("dragging across rows selects them (#208)", () => {
    expect(dragSelect(order, [], 1, 3)).toEqual({ selection: ["b", "c", "d"], anchor: "b" });
    // Upwards: the row under the pointer is the last one (keyboard moves go on from it).
    expect(dragSelect(order, [], 3, 1)).toEqual({ selection: ["d", "c", "b"], anchor: "d" });
    // Past either end of the list: up to its first or last row.
    expect(dragSelect(order, [], 2, 99).selection).toEqual(["c", "d", "e"]);
    expect(dragSelect(order, [], 2, -5).selection).toEqual(["c", "b", "a"]);
    // With Ctrl: added to what was selected, nothing twice.
    expect(dragSelect(order, ["a", "c"], 2, 3).selection).toEqual(["a", "c", "d"]);
  });
});

describe("columns", () => {
  it("resizing moves only the dragged edge, taking room from the columns it moves towards", () => {
    const cols = resolveColumns(["name", "size", "status", "progress"]);
    const w = [300, 84, 150, 210]; // name (on screen), size, status, progress
    // Status' edge: progress gives up what status gains, size stays.
    expect(resizeEdge(cols, 2, w, 40)).toEqual({ size: 84, status: 190, progress: 170 });
    // The name's edge: size gives up its 20 px above its minimum, then status the rest.
    expect(resizeEdge(cols, 0, w, 50)).toEqual({ size: 64, status: 120, progress: 210 });
    // Back to the left: size, then the name down to the room it keeps (220), give way to status.
    expect(resizeEdge(cols, 1, w, -100)).toEqual({ size: 64, status: 250, progress: 210 });
    // Never past every column's minimum: the edge stops.
    expect(resizeEdge(cols, 2, w, 1000)).toEqual({ size: 84, status: 240, progress: 120 });
  });
  it("follows the saved order and always shows the name", () => {
    expect(resolveColumns(["speed", "size"]).map((c) => c.key)).toEqual(["name", "speed", "size"]);
    expect(resolveColumns(["size", "name", "size", "bogus", "eta"]).map((c) => c.key)).toEqual(["size", "name", "eta"]);
    expect(toggleColumn(["name", "size"], "eta")).toEqual(["name", "size", "eta"]);
    expect(toggleColumn(["name", "size"], "size")).toEqual(["name"]);
    expect(toggleColumn(["name"], "name")).toEqual(["name"]);
  });
  it("puts a returning column before the next one it precedes, and keeps a custom order", () => {
    expect(toggleColumn(["name", "speed"], "size")).toEqual(["name", "size", "speed"]);
    expect(toggleColumn(["speed", "name", "size"], "eta")).toEqual(["speed", "name", "size", "eta"]);
    expect(toggleColumn(["speed", "name", "size"], "size")).toEqual(["speed", "name"]);
  });
  it("moves a column to where another one is", () => {
    const order = ["name", "size", "status", "progress"];
    expect(moveColumn(order, "name", "status")).toEqual(["size", "status", "name", "progress"]);
    expect(moveColumn(order, "progress", "size")).toEqual(["name", "progress", "size", "status"]);
    expect(moveColumn(order, "size", "size")).toEqual(order);
    expect(moveColumn(order, "size", "eta")).toEqual(order);
  });
  it("builds the grid template with persisted widths and minimums", () => {
    const cols = resolveColumns(["name", "size", "speed"]);
    expect(gridTemplate(cols, { size: 40, speed: 120 })).toBe("36px minmax(160px, 1fr) 64px 120px 40px");
  });
  it("fits the columns to the list's width instead of scrolling sideways", () => {
    const cols = resolveColumns(undefined);
    const keys = (r: { cols: { key: string }[] }) => r.cols.map((c) => c.key);
    // Wide enough: nothing changes.
    expect(fitColumns(cols, {}, 1400)).toEqual({ cols, widths: {} });
    for (const width of [1100, 838, 700, 560, 480, 420]) {
      const fit = fitColumns(cols, {}, width);
      expect(minRowWidth(fit.cols, fit.widths), `at ${width}px`).toBeLessThanOrEqual(width);
      expect(keys(fit)).toContain("name");
      expect(keys(fit)).toContain("progress");
    }
    // A bit too narrow: columns narrow first, the least useful one goes.
    expect(keys(fitColumns(cols, {}, 1000))).toEqual(["name", "size", "status", "progress", "speed", "eta", "added"]);
    expect(keys(fitColumns(cols, {}, 838))).not.toContain("added");
    expect(keys(fitColumns(cols, {}, 480))).toEqual(["name", "progress"]);
    // Columns the user widened give way too.
    const wide = fitColumns(cols, { progress: 400 }, 900);
    expect(minRowWidth(wide.cols, wide.widths)).toBeLessThanOrEqual(900);
  });
});

describe("present", () => {
  it("starts the per-download limit at the saved rate and clears it when switched off (#346)", () => {
    expect(toggledSpeedLimit(true, 800 * 1024)).toBe(800 * 1024);
    expect(toggledSpeedLimit(false, 800 * 1024)).toBe(0);
  });
  it("falls back to 2 MB/s when the saved rate is unlimited or unavailable", () => {
    expect(toggledSpeedLimit(true, 0)).toBe(2 * 1024 * 1024);
    expect(toggledSpeedLimit(true, undefined)).toBe(2 * 1024 * 1024);
  });
  it("status and progress", () => {
    expect(statusView(item({ status: "failed", error: "403 Forbidden" })).detail).toBe("403 Forbidden");
    expect(statusView(item(), { id: "a", status: "paused", downloaded: 1, speed: 0, connections: 0 }).label).toBe("Paused");
    expect(progressOf(item()).fraction).toBe(0.25);
    expect(progressOf(item({ size: null })).fraction).toBeNull();
    expect(progressOf(item({ status: "completed", size: null })).pct).toBe(100);
  });
  it("leaves the Missing filter to the file check (#225)", () => {
    expect(matchesFilter("completed", "missing")).toBe(false);
    expect(statusView(item({ status: "completed" }))).toMatchObject({ label: "Completed", tone: "success", icon: "status-completed" });
  });
  it("filters", () => {
    expect(matchesFilter("downloading", "active")).toBe(true);
    expect(matchesFilter("paused", "queued")).toBe(true);
    expect(matchesFilter("completed", "failed")).toBe(false);
  });
  it("file visuals", () => {
    expect(fileVisual(item({ fileName: "movie.MKV" })).icon).toBe("file-video");
    expect(fileVisual(item({ kind: "torrent" })).icon).toBe("magnet");
    expect(fileVisual(item({ fileName: "noext", category: "music" })).icon).toBe("file-audio");
  });
  it("url helpers", () => {
    expect(looksLikeUrl("https://a.b/c")).toBe(true);
    expect(looksLikeUrl("hello world")).toBe(false);
    expect(isTorrentLink("https://x.org/a.torrent?dl=1")).toBe(true);
    expect(isTorrentLink("magnet:?xt=urn:btih:1")).toBe(true);
    expect(extractUrls("# comment\nhttps://a.com/x.zip\r\nnot a url https://a.com/x.zip ftp://h/f")).toEqual(["https://a.com/x.zip", "ftp://h/f"]);
  });
  it("base64 and truncation", () => {
    expect(bytesToBase64(new Uint8Array([77, 97, 110]))).toBe("TWFu");
    const t = middleTruncate("a-very-long-file-name-that-keeps-going-and-going.tar.gz", 30);
    expect(t.length).toBeLessThanOrEqual(30);
    expect(t.endsWith(".gz")).toBe(true);
  });
});

describe("own folder for a download (#223)", () => {
  it("names it after the file, without the extension", async () => {
    const { ownFolderName } = await import("./paths");
    expect(ownFolderName("Example.zip")).toBe("Example");
    expect(ownFolderName("archive.tar.gz")).toBe("archive.tar");
    expect(ownFolderName("README")).toBe("README");
    expect(ownFolderName("Notes. .txt")).toBe("Notes");
    expect(ownFolderName(".zip")).toBe(".zip");
  });
});

describe("ring buffer & paths", () => {
  it("keeps the newest samples in order", () => {
    const r = new Ring(3);
    [1, 2, 3, 4, 5].forEach((v) => r.push(v));
    expect(r.values()).toEqual([3, 4, 5]);
    expect(r.max()).toBe(5);
    expect(r.size).toBe(3);
  });
  it("builds closed area paths", () => {
    const { line, area } = smoothPath([0, 5, 10], 100, 40);
    expect(line.startsWith("M0.0")).toBe(true);
    expect(area.endsWith("Z")).toBe(true);
    expect(smoothPath([1], 10, 10)).toEqual({ line: "", area: "" });
  });
});

describe("torrent tree", () => {
  it("groups by folder with sizes and tri-state selection", () => {
    const t = buildTree([
      { index: 0, path: "docs/a.pdf", size: 10 },
      { index: 1, path: "docs/b.pdf", size: 5 },
      { index: 2, path: "big.iso", size: 100 },
    ]);
    expect(t.size).toBe(115);
    expect(t.children.map((c) => c.name)).toEqual(["docs", "big.iso"]);
    const docs = t.children[0];
    expect(docs.size).toBe(15);
    expect(nodeState(docs, new Set([0]))).toBe("some");
    expect(nodeState(docs, new Set([0, 1]))).toBe("all");
    expect(nodeState(docs, new Set([2]))).toBe("none");
  });
});

describe("categoryForFiles (torrent window)", () => {
  const cats = [
    { id: "video", extensions: ["mp4", "mkv"] },
    { id: "compressed", extensions: [".ISO", "zip"] },
    { id: "other", extensions: [] },
  ];
  it("takes the category of the largest file", () => {
    const files = [
      { path: "Show/sample.mkv", size: 20 },
      { path: "Show/disc.iso", size: 4000 },
      { path: "Show/info.nfo", size: 1 },
    ];
    expect(categoryForFiles(files, cats)).toBe("compressed");
    expect(categoryForFiles([{ path: "movie.MKV", size: 5 }], cats)).toBe("video");
  });
  it("falls back to Other", () => {
    expect(categoryForFiles([{ path: "readme", size: 5 }], cats)).toBe("other");
    expect(categoryForFiles([], cats)).toBe("other");
  });
});
