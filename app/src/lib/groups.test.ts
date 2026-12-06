import { describe, expect, it } from "vitest";
import {
  buildRows,
  customGroupKey,
  groupLabel,
  type ListRow,
  nameStem,
  nameTokens,
  pruneGroups,
  putInGroup,
  removeFromGroups,
  rowItems,
  rowSelection,
  similarGroups,
  similarNames,
} from "./groups";

const GTA = "Grand_Theft_Auto_VI_Xbox_Recompile_--_fitgirl-repacks.site_--_";

// A list like the one in the feature request, newest first.
const NAMES: Record<string, string> = {
  p60: `${GTA}.part60 (1).rar`,
  p59: `${GTA}.part59.rar`,
  p58: `${GTA}.part58 (1).rar`,
  ceng1: "ceng101practice (1).zip",
  ceng: "ceng101practice.zip",
  song: "aloboi-dies-irae-just-raw-gonio-visual-128-ytshorts.savetube.me.mp3",
  vid1: "Aloboi - Dies Irae (Just Raw) {Gonio visual} [EJ3T3fN65BY].mp4",
  vid2: "Aloboi - Dies Irae (Just Raw) {Gonio visual} [EJ3T3fN65BY].mp4",
  mp3: "Aloboi - Dies Irae (Just Raw) {Gonio visual} [EJ3T3fN65BY].mp3",
  p76: `${GTA}.part76.rar`,
  p75: `${GTA}.part75.rar`,
  iso: "ubuntu-26.04-desktop-amd64.iso",
  pdf: "Q3-financial-report-2026.pdf",
};
const ORDER = Object.keys(NAMES);
const nameOf = (id: string) => NAMES[id];
const closed = { similar: true, custom: [], open: new Set<string>() };

const shape = (rows: ListRow[]) => rows.map((r) => (r.kind === "group" ? `[${r.ids.join(",")}]` : r.id));

describe("names", () => {
  it("drops extensions, copy numbers and part numbers", () => {
    expect(nameStem(`${GTA}.part60 (1).rar`)).toBe(`${GTA.replace(/_--_$/, "")}`);
    expect(nameStem("ceng101practice (1).zip")).toBe("ceng101practice");
    expect(nameStem("backup.7z.003")).toBe("backup");
    expect(nameStem("movie.r01")).toBe("movie");
    expect(nameStem("Report - Copy (2).docx")).toBe("Report");
    expect(nameStem("Game CD2.iso")).toBe("Game");
    expect(nameStem("Talk [abc].f137.mp4")).toBe("Talk [abc]");
    // A year or a quality in brackets is part of the name.
    expect(nameStem("Sintel (2010) 4K.mkv")).toBe("Sintel (2010) 4K");
  });

  it("treats numbers alike, so episodes and versions match", () => {
    expect(nameTokens("Show S01E02.mkv")).toEqual(nameTokens("Show S01E03.mkv"));
    expect(nameTokens("podcast-episode-212.mp3")).toEqual(["podcast", "episode", "#"]);
  });

  it("finds names alike without lumping different things together", () => {
    const like = (a: string, b: string) => similarNames(nameTokens(a), nameTokens(b));
    expect(like(NAMES.vid1, NAMES.song)).toBe(true);
    expect(like(NAMES.p60, NAMES.p76)).toBe(true);
    expect(like("1.mp4", "2.mp4")).toBe(false);
    expect(like("The Best of Queen.mp3", "The Best of ABBA.mp3")).toBe(false);
    expect(like("Rick Astley - Never Gonna Give You Up.mp4", "Rick Astley - Together Forever.mp4")).toBe(false);
    expect(like("lecture-08-distributed-systems.mp4", "lecture-09-operating-systems.mp4")).toBe(false);
  });

  it("names a group by what its files share", () => {
    expect(groupLabel([NAMES.p60, NAMES.p59, NAMES.p76])).toBe("Grand_Theft_Auto_VI_Xbox_Recompile_--_fitgirl-repacks.site");
    expect(groupLabel([NAMES.ceng1, NAMES.ceng])).toBe("ceng101practice");
    expect(groupLabel(["podcast-episode-212.mp3", "podcast-episode-213.mp3"])).toBe("podcast-episode");
    // Little in common, written differently: the shortest name.
    expect(groupLabel([NAMES.song, NAMES.vid1])).toBe("Aloboi - Dies Irae (Just Raw) {Gonio visual} [EJ3T3fN65BY]");
  });
});

describe("rows", () => {
  it("groups similar downloads where their first one is", () => {
    const groups = similarGroups(ORDER, nameOf);
    expect(new Set(groups.values()).size).toBe(3);
    expect(shape(buildRows(ORDER, nameOf, closed))).toEqual([
      "[p60,p59,p58,p76,p75]",
      "[ceng1,ceng]",
      "[song,vid1,vid2,mp3]",
      "iso",
      "pdf",
    ]);
  });

  it("shows every download on its own with grouping off", () => {
    expect(shape(buildRows(ORDER, nameOf, { ...closed, similar: false }))).toEqual(ORDER);
  });

  it("shows an open group's downloads under it", () => {
    const key = buildRows(ORDER, nameOf, closed).find((r) => r.kind === "group" && r.ids.includes("ceng"))!.key;
    const rows = buildRows(ORDER, nameOf, { ...closed, open: new Set([key]) });
    const at = rows.findIndex((r) => r.key === key);
    expect(rows.slice(at, at + 3).map((r) => r.key)).toEqual([key, "ceng1", "ceng"]);
    expect(rows[at + 1]).toMatchObject({ kind: "item", group: key });
  });

  it("shows the user's groups, with grouping off too, before groups found by name", () => {
    const custom = [{ id: "mine", name: "Course", items: ["pdf", "ceng", "gone"] }];
    const rows = buildRows(ORDER, nameOf, { similar: false, custom, open: new Set() });
    expect(shape(rows)).toEqual(["p60", "p59", "p58", "ceng1", "[ceng,pdf]", "song", "vid1", "vid2", "mp3", "p76", "p75", "iso"]);
    expect(rows[4]).toMatchObject({ key: customGroupKey("mine"), name: "Course", custom: true });
    // With grouping on, what's left of a set still groups.
    const both = buildRows(ORDER, nameOf, { similar: true, custom, open: new Set() });
    expect(shape(both)).toEqual(["[p60,p59,p58,p76,p75]", "ceng1", "[ceng,pdf]", "[song,vid1,vid2,mp3]", "iso"]);
  });
});

describe("selection", () => {
  const rows = buildRows(ORDER, nameOf, closed);
  const gta = rows[0].key;
  const ceng = rows[1].key;

  it("a group's row stands for all of it", () => {
    expect(rowItems(rows, [ceng, "iso"])).toEqual(["ceng1", "ceng", "iso"]);
  });

  it("shows a closed group as selected only when all of it is", () => {
    expect(rowSelection(rows, ["ceng1", "ceng", "iso"])).toEqual([ceng, "iso"]);
    expect(rowSelection(rows, ["ceng1", "iso"])).toEqual(["iso"]);
  });

  it("keeps the keyboard on an open group's row", () => {
    const open = buildRows(ORDER, nameOf, { ...closed, open: new Set([gta]) });
    const all = ["p60", "p59", "p58", "p76", "p75"];
    expect(rowSelection(open, all)).toEqual(all);
    expect(rowSelection(open, all, gta)).toEqual([...all, gta]);
    expect(rowSelection(open, all, "p59")).toEqual(["p60", "p58", "p76", "p75", "p59"]);
  });
});

describe("the user's groups", () => {
  const groups = [
    { id: "a", name: "A", items: ["1", "2"] },
    { id: "b", name: "B", items: ["3"] },
  ];

  it("moves downloads into a group, out of others", () => {
    expect(putInGroup(groups, ["3", "4"], groups[0])).toEqual([{ id: "a", name: "A", items: ["1", "2", "3", "4"] }]);
    expect(putInGroup(groups, ["2"], { id: "c", name: "C", items: [] })).toEqual([
      { id: "a", name: "A", items: ["1"] },
      { id: "b", name: "B", items: ["3"] },
      { id: "c", name: "C", items: ["2"] },
    ]);
  });

  it("drops groups left empty", () => {
    expect(removeFromGroups(groups, ["3", "1"])).toEqual([{ id: "a", name: "A", items: ["2"] }]);
    expect(pruneGroups(groups, (id) => id !== "3")).toEqual([groups[0]]);
  });
});
