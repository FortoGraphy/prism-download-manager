import { beforeEach, describe, expect, it } from "vitest";
import { setAsleep } from "./asleep";
import { handleEvent, useApp, visibleItems } from "./store";
import type { DownloadItem, Progress, Status } from "./types";

const item = (status: Status): DownloadItem => ({
  id: "a",
  kind: "http",
  url: "https://example.com/file.zip",
  fileName: "file.zip",
  saveDir: "/downloads",
  size: 1000,
  downloaded: 1000,
  status,
  category: "compressed",
  description: "",
  addedAt: 0,
  connections: 8,
  speedLimit: 0,
  trashed: false,
  position: 0,
  mirrors: [],
});
const progress = (downloaded: number): Progress => ({ id: "a", status: "downloading", downloaded, size: 1000, speed: 5000, connections: 8 });

describe("numbered downloads (#584)", () => {
  const parts = ["part10.zip", "part2.zip", "part1.zip"].map((fileName, position) => ({
    ...item("idle"), id: fileName, fileName, queueId: "q", position,
  }));
  const items = Object.fromEntries(parts.map((part) => [part.id, part]));
  const names = ["part1.zip", "part2.zip", "part10.zip"];

  it("compares numbers in file names in both directions", () => {
    for (const dir of [1, -1] as const) {
      const sorted = visibleItems({ ...useApp.getState(), items, sort: { key: "name", dir } });
      expect(sorted.map((i) => i.fileName)).toEqual(dir === 1 ? names : [...names].reverse());
    }
  });

  it("breaks ties by name without changing newest-first or manual queue order", () => {
    const state = { ...useApp.getState(), items, sort: { key: "added", dir: -1 } as const };
    expect(visibleItems(state).map((i) => i.fileName)).toEqual(names);
    const newer = { ...parts[0], addedAt: 1 };
    expect(visibleItems({ ...state, items: { ...items, [newer.id]: newer } })[0]).toBe(newer);
    expect(visibleItems({ ...state, view: { kind: "queue", id: "q" } })).toEqual(parts);
  });
});

describe("live progress (#41)", () => {
  beforeEach(() => useApp.setState({ items: { a: item("downloading") }, progress: {} }));

  it("progress that arrives after the download finished doesn't bring it back", () => {
    handleEvent({ type: "progress", payload: [progress(900)] });
    expect(useApp.getState().progress.a?.downloaded).toBe(900);
    handleEvent({ type: "itemUpdated", payload: item("completed") });
    expect(useApp.getState().progress.a).toBeUndefined();
    // A late tick: the row must stay completed.
    handleEvent({ type: "progress", payload: [progress(1000)] });
    expect(useApp.getState().progress.a).toBeUndefined();
    expect(useApp.getState().items.a.status).toBe("completed");
  });

  it("a download started again shows its progress", () => {
    handleEvent({ type: "itemUpdated", payload: item("completed") });
    handleEvent({ type: "itemUpdated", payload: item("connecting") });
    handleEvent({ type: "progress", payload: [progress(10)] });
    expect(useApp.getState().progress.a?.downloaded).toBe(10);
  });

  it("the whole list sent again drops the progress of downloads that stopped", () => {
    handleEvent({ type: "progress", payload: [progress(500)] });
    handleEvent({ type: "itemsAdded", payload: [item("completed")] });
    expect(useApp.getState().progress.a).toBeUndefined();
    expect(useApp.getState().items.a.status).toBe("completed");
  });
});

describe("a window that can't be seen (#396)", () => {
  beforeEach(() => useApp.setState({ items: { a: item("downloading") }, progress: {} }));

  it("keeps the latest progress while asleep and shows it when it's back", () => {
    setAsleep(true);
    handleEvent({ type: "progress", payload: [progress(100)] });
    handleEvent({ type: "progress", payload: [progress(200)] });
    expect(useApp.getState().progress.a).toBeUndefined();
    setAsleep(false);
    expect(useApp.getState().progress.a?.downloaded).toBe(200);
    handleEvent({ type: "progress", payload: [progress(300)] });
    expect(useApp.getState().progress.a?.downloaded).toBe(300);
  });

  it("a download that finished meanwhile stays finished (#41)", () => {
    setAsleep(true);
    handleEvent({ type: "progress", payload: [progress(900)] });
    handleEvent({ type: "itemUpdated", payload: item("completed") });
    setAsleep(false);
    expect(useApp.getState().progress.a).toBeUndefined();
    expect(useApp.getState().items.a.status).toBe("completed");
  });
});
