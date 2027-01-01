import { describe, expect, it } from "vitest";
import { type AppState, useApp } from "../lib/store";
import type { DownloadItem, Progress } from "../lib/types";
import { createListSelector } from "./useListing";

const item = (id: string, addedAt: number) =>
  ({ id, addedAt, fileName: id, status: "downloading", queueId: "q", position: addedAt, url: "", description: "" }) as DownloadItem;
const state: AppState = { ...useApp.getInitialState(), items: { a: item("a", 1), b: item("b", 2) } };
const progress = (id: string): Progress => ({ id, status: "paused", speed: 10, fraction: 0.5, etaSecs: 5, downloaded: 10, connections: 1 });

describe("visible download ids", () => {
  it("skips the list scan on progress and selection changes and keeps equal results stable", () => {
    const select = createListSelector();
    let reads = 0;
    const items = {
      get a() {
        reads++;
        return state.items.a;
      },
      b: state.items.b,
    };
    const ids = select({ ...state, items }, "all");
    expect(select({ ...state, items, progress: { a: progress("a") } }, "all")).toBe(ids);
    expect(select({ ...state, items, selection: ["b"] }, "all")).toBe(ids);
    expect(reads).toBe(1);
    expect(select(state, "all")).toBe(ids);
  });

  it("updates on queue, item, search and sort changes", () => {
    const select = createListSelector();
    const queue: AppState = { ...state, view: { kind: "queue", id: "q" } };
    expect(select(state, "all")).toEqual(["b", "a"]);
    expect(select(queue, "all")).toEqual(["a", "b"]);
    expect(select({ ...queue, items: { ...queue.items, a: { ...queue.items.a, position: 3 } } }, "all")).toEqual(["b", "a"]);
    expect(select({ ...state, search: "b" }, "all")).toEqual(["b"]);
    expect(select(state, "all")).toEqual(["b", "a"]);
    expect(select({ ...state, sort: { key: "name", dir: 1 } }, "all")).toEqual(["a", "b"]);
  });

  it.each(["speed", "progress", "eta"] as const)("tracks live %s order", (key) => {
    const select = createListSelector();
    const sort = { key, dir: 1 as const };
    const first = select({ ...state, sort, progress: { a: progress("a") } }, "all");
    expect(select({ ...state, sort, progress: { b: progress("b") } }, "all")).toEqual([...first].reverse());
  });

  it("reads live status and missing files across filter changes", () => {
    const select = createListSelector();
    const paused = { ...state, progress: { a: progress("a") } };
    expect(select(state, "all")).toEqual(["b", "a"]);
    expect(select(paused, "active")).toEqual(["b"]);
    expect(select(state, "active")).toEqual(["b", "a"]);
    const done: AppState = { ...state, progress: { a: { ...progress("a"), status: "completed" } } };
    expect(select(done, "missing")).toEqual([]);
    expect(select({ ...done, missing: { a: true } }, "missing")).toEqual(["a"]);
    expect(select(done, "all")).toEqual(["b", "a"]);
  });
});
