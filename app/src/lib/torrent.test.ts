import { describe, expect, it } from "vitest";
import { activeTab, nodePriority, nodeProgress, paneTabs, squareLevel, treeRows, wholePercent } from "./torrent";
import { buildTree } from "./tree";
import type { TorrentContentFile, TorrentPriority } from "./types";

const file = (index: number, path: string, size: number, downloaded: number | null, priority: TorrentPriority = "normal"): TorrentContentFile => ({ index, path, size, downloaded, priority });
const setup = (list: TorrentContentFile[]) => ({ root: buildTree(list), files: new Map(list.map((f) => [f.index, f])) });

describe("the pane's tabs", () => {
  it("has files and pieces for torrents only", () => {
    expect(paneTabs("torrent")).toEqual(["files", "pieces", "connections", "speed", "info"]);
    expect(paneTabs("http")).toEqual(["connections", "speed", "info"]);
  });

  it("falls back when the picked tab isn't there", () => {
    expect(activeTab("torrent", "files")).toBe("files");
    expect(activeTab("http", "files")).toBe("connections");
    expect(activeTab("video", "speed")).toBe("speed");
  });
});

describe("a torrent's files", () => {
  const { root, files } = setup([file(0, "s1/e1.mkv", 100, 100), file(1, "s1/e2.mkv", 100, 50, "high"), file(2, "s1/extra.txt", 800, 0, "skip"), file(3, "poster.jpg", 10, 0, "low")]);
  const [folder, poster] = root.children;

  it("a folder adds up the files it downloads", () => {
    expect(nodeProgress(folder, files)).toBe(0.75);
    expect(nodeProgress(poster, files)).toBe(0);
  });

  it("a folder of skipped files adds up all of them, an empty file is whole", () => {
    const only = setup([file(0, "x/a", 100, 25, "skip")]);
    expect(nodeProgress(only.root.children[0], only.files)).toBe(0.25);
    const empty = setup([file(0, "a", 0, 0)]);
    expect(nodeProgress(empty.root.children[0], empty.files)).toBe(1);
  });

  it("says nothing while the data is being checked", () => {
    const checking = setup([file(0, "x/a", 5, 5), file(1, "x/b", 5, null)]);
    expect(nodeProgress(checking.root.children[0], checking.files)).toBeNull();
  });

  it("a folder has a priority when its files share it", () => {
    expect(nodePriority(folder, files)).toBe("mixed");
    expect(nodePriority(poster, files)).toBe("low");
    const same = setup([file(0, "x/a", 1, 0, "high"), file(1, "x/b", 1, 0, "high")]);
    expect(nodePriority(same.root.children[0], same.files)).toBe("high");
  });

  it("lists the files of open folders", () => {
    expect(treeRows(root, new Set()).map((r) => r.node.name)).toEqual(["s1", "poster.jpg"]);
    expect(treeRows(root, new Set(["s1"])).map((r) => [r.node.name, r.depth])).toEqual([
      ["s1", 0],
      ["e1.mkv", 1],
      ["e2.mkv", 1],
      ["extra.txt", 1],
      ["poster.jpg", 0],
    ]);
  });
});

it("100 % only when everything is in", () => {
  expect([0, 0.29, 0.9999, 1].map(wholePercent)).toEqual([0, 29, 99, 100]);
});

it("a square is full or empty only when all its pieces are", () => {
  expect([0, 0.01, 0.5, 0.99, 1].map(squareLevel)).toEqual([0, 1, 2, 3, 4]);
});
