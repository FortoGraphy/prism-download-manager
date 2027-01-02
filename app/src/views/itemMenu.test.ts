import { describe, expect, it, vi } from "vitest";
import { actions } from "../lib/actions";
import { api } from "../lib/api";
import { useApp } from "../lib/store";
import { useUi } from "../lib/ui";
import type { Category, DownloadItem, Queue } from "../lib/types";
import { itemMenu } from "./itemMenu";

const cat = (id: string, position: number): Category => ({ id, name: id, icon: "custom-folder", extensions: [], saveDir: null, builtin: false, position });
const queue = (id: string, position: number): Queue => ({
  id,
  name: id,
  maxConcurrent: 2,
  speedLimit: 0,
  position,
  builtin: false,
  running: false,
  schedule: { enabled: false, startTime: "01:00", stopTime: null, days: [], onceDate: null, retryFailed: true, onComplete: { type: "none" }, wake: false },
});
const item = (id: string, category: string) => ({ id, category, status: "paused", trashed: false, fileName: `${id}.zip` }) as DownloadItem;

describe("item menu: Move to category", () => {
  it("lists every category, ticks the shared one and moves all selected downloads", () => {
    useApp.setState({
      categories: [cat("music", 0), cat("work", 1)],
      items: { a: item("a", "work"), b: item("b", "work"), c: item("c", "music") },
    });
    const move = vi.spyOn(actions, "moveToCategory").mockImplementation(() => {});

    const entries = (ids: string[]) => itemMenu(ids).find((e) => "label" in e && e.label === "Move to category");
    const sub = (ids: string[]) => (entries(ids) as { submenu: Array<{ label: string; checked: boolean; onSelect: () => void }> }).submenu;

    expect(sub(["a", "b"]).map((e) => [e.label, e.checked])).toEqual([
      ["music", false],
      ["work", true],
    ]);
    // Mixed categories: nothing ticked.
    expect(sub(["a", "c"]).some((e) => e.checked)).toBe(false);

    sub(["a", "b", "c"])[0]!.onSelect();
    expect(move).toHaveBeenCalledWith(["a", "b", "c"], "music");
    move.mockRestore();
  });
});

describe("item menu: Move to queue", () => {
  it("includes New queue and opens the dialog with selected ids", () => {
    useApp.setState({
      queues: [queue("main", 0)],
      items: { a: item("a", "work"), b: item("b", "work") },
    });
    useUi.setState({ dialog: null });

    const entry = itemMenu(["a", "b"]).find((e) => "label" in e && e.label === "Move to queue");
    const sub = (entry as { submenu: Array<{ label?: string; icon?: string; onSelect?: () => void }> }).submenu;
    const create = sub.find((e) => e.label === "New queue");

    expect(create).toBeDefined();
    expect(create?.icon).toBe("plus");
    create?.onSelect?.();
    expect(useUi.getState().dialog).toEqual({ kind: "newQueue", ids: ["a", "b"] });
  });
});

describe("item menu: Look up on VirusTotal", () => {
  const complete = (over: Partial<DownloadItem> = {}): DownloadItem => ({
    ...item("a", "work"), kind: "http", status: "completed", ...over,
  });
  const lookup = (ids: string[]) => itemMenu(ids).find((e) => "label" in e && e.label === "Look up on VirusTotal");
  const torrent = (fileCount: number): Partial<DownloadItem> => ({
    kind: "torrent",
    fileName: "album",
    request: { layout: { files: Array.from({ length: fileCount }, (_, index) => ({ index, path: `${index}.bin`, size: 1 })) } },
  });

  it("only starts on click and ignores a second click while reading the file", async () => {
    vi.useFakeTimers();
    useApp.setState({ items: { a: complete() }, missing: {} });
    useUi.setState({ toasts: [] });
    const call = vi.spyOn(api, "lookUpOnVirusTotal").mockImplementation(() => new Promise<void>((resolve) => setTimeout(resolve, 2000)));
    try {
      const entry = lookup(["a"]);
      expect(call).not.toHaveBeenCalled();
      if (!entry || !("onSelect" in entry)) throw new Error("Missing lookup action");
      entry.onSelect?.();
      expect(lookup(["a"])).toMatchObject({ disabled: true });
      entry.onSelect?.();
      expect(call).toHaveBeenCalledExactlyOnceWith("a");
      await vi.advanceTimersByTimeAsync(1000);
      expect(useUi.getState().toasts.at(-1)?.title).toBe("Reading the file…");
      await vi.advanceTimersByTimeAsync(1000);
      expect(useUi.getState().toasts).toHaveLength(0);
      expect(lookup(["a"])).toMatchObject({ disabled: false });
    } finally {
      vi.clearAllTimers();
      vi.useRealTimers();
      call.mockRestore();
    }
  });

  it("requires a known single-file layout for torrents", () => {
    useApp.setState({
      items: {
        one: complete({ id: "one", ...torrent(1) }),
        folder: complete({ id: "folder", ...torrent(2) }),
        unknown: complete({ id: "unknown", kind: "torrent" }),
      },
      missing: {},
    });
    expect(lookup(["one"])).toBeDefined();
    expect(lookup(["folder"])).toBeUndefined();
    expect(lookup(["unknown"])).toBeUndefined();
  });

  it("hides it for unfinished, trashed, missing or multiple downloads", () => {
    useApp.setState({
      items: { a: complete(), b: complete({ id: "b" }) },
      missing: {},
    });
    expect(lookup(["a", "b"])).toBeUndefined();
    for (const status of ["idle", "paused", "downloading", "failed"] as const) {
      useApp.setState({ items: { a: complete({ status }) } });
      expect(lookup(["a"]), status).toBeUndefined();
    }
    useApp.setState({ items: { a: complete({ trashed: true }) } });
    expect(lookup(["a"])).toBeUndefined();
    useApp.setState({ items: { a: complete() }, missing: { a: true } });
    expect(lookup(["a"])).toBeUndefined();
  });

  it("reports a failed lookup with the usual error toast", async () => {
    vi.useFakeTimers();
    useApp.setState({ items: { a: complete() }, missing: {} });
    useUi.setState({ toasts: [] });
    const call = vi.spyOn(api, "lookUpOnVirusTotal").mockRejectedValue("Could not open the file");
    try {
      const entry = lookup(["a"]);
      if (entry && "onSelect" in entry) entry.onSelect?.();
      await vi.advanceTimersByTimeAsync(0);
      expect(call).toHaveBeenCalledExactlyOnceWith("a");
      expect(useUi.getState().toasts.at(-1)).toMatchObject({
        kind: "error",
        title: "Could not look up on VirusTotal",
        body: "Could not open the file",
      });
    } finally {
      vi.clearAllTimers();
      vi.useRealTimers();
      call.mockRestore();
    }
  });
});
