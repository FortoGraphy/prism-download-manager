import { describe, expect, it, vi } from "vitest";
import { actions } from "../lib/actions";
import { useApp } from "../lib/store";
import type { Category, DownloadItem } from "../lib/types";
import { itemMenu } from "./itemMenu";

const cat = (id: string, position: number): Category => ({ id, name: id, icon: "custom-folder", extensions: [], saveDir: null, builtin: false, position });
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
