// Download table column model. Visibility and order are persisted in settings.appearance.visibleColumns
// (the columns shown, left to right), widths (a per-viewer convenience) in localStorage.

import { tk } from "./i18n";
import type { SortKey } from "./store";

export type ColumnKey =
  | "name"
  | "size"
  | "status"
  | "progress"
  | "speed"
  | "eta"
  | "lastTry"
  | "added"
  | "saveDir"
  | "category"
  | "description";

export interface ColumnDef {
  key: ColumnKey;
  /** Marked for translation: show it with `t(label)`. */
  label: string;
  width: number;
  min: number;
  align?: "end";
  sort?: SortKey;
}

export const COLUMNS: ColumnDef[] = [
  { key: "name", label: tk("Name"), width: 0, min: 160, sort: "name" },
  { key: "size", label: tk("Size"), width: 84, min: 64, align: "end", sort: "size" },
  { key: "status", label: tk("Status"), width: 150, min: 96, sort: "status" },
  { key: "progress", label: tk("Progress"), width: 210, min: 120, sort: "progress" },
  { key: "speed", label: tk("Speed"), width: 92, min: 70, align: "end", sort: "speed" },
  { key: "eta", label: tk("Time left"), width: 84, min: 64, align: "end", sort: "eta" },
  { key: "lastTry", label: tk("Last try"), width: 132, min: 80, align: "end", sort: "lastTry" },
  { key: "added", label: tk("Added"), width: 132, min: 80, align: "end", sort: "added" },
  { key: "saveDir", label: tk("Folder"), width: 200, min: 100, sort: "dir" },
  { key: "category", label: tk("Category"), width: 108, min: 80, sort: "category" },
  { key: "description", label: tk("Description"), width: 200, min: 100 },
];

export const COLUMN_KEYS = COLUMNS.map((c) => c.key);

const DEFAULT_VISIBLE: ColumnKey[] = ["name", "size", "status", "progress", "speed", "eta", "added"];

/** The columns to show, in the order of `visible` (#224); the name column is always shown. */
export function resolveColumns(visible: string[] | undefined): ColumnDef[] {
  const out: ColumnDef[] = [];
  for (const key of visible?.length ? visible : DEFAULT_VISIBLE) {
    const col = COLUMNS.find((c) => c.key === key);
    if (col && !out.includes(col)) out.push(col);
  }
  if (!out.some((c) => c.key === "name")) out.unshift(COLUMNS[0]!);
  return out;
}

/** Shows or hides a column; a column that comes back goes before the next one it precedes in the default order. */
export function toggleColumn(visible: string[], key: ColumnKey): string[] {
  if (key === "name") return visible;
  const keys = resolveColumns(visible).map((c) => c.key);
  if (keys.includes(key)) return keys.filter((k) => k !== key);
  const next = COLUMN_KEYS.slice(COLUMN_KEYS.indexOf(key) + 1).find((k) => keys.includes(k));
  const at = next ? keys.indexOf(next) : keys.length;
  return [...keys.slice(0, at), key, ...keys.slice(at)];
}

/** Moves `from` to where `to` is: past it when it came from before it, before it otherwise. */
export function moveColumn(visible: string[], from: ColumnKey, to: ColumnKey): string[] {
  const keys = resolveColumns(visible).map((c) => c.key);
  const a = keys.indexOf(from);
  const b = keys.indexOf(to);
  if (a < 0 || b < 0 || a === b) return keys;
  keys.splice(a, 1);
  keys.splice(b, 0, from);
  return keys;
}

/** CSS grid template: leading checkbox, columns (name flexes), trailing actions. */
export function gridTemplate(cols: ColumnDef[], widths: Partial<Record<ColumnKey, number>>): string {
  const parts = cols.map((c) => {
    if (c.key === "name") return `minmax(${widths.name ?? c.min}px, 1fr)`;
    return `${Math.max(c.min, widths[c.key] ?? c.width)}px`;
  });
  return `36px ${parts.join(" ")} 40px`;
}

/** Minimum width of the whole row, so narrow windows scroll horizontally instead of squashing. */
export function minRowWidth(cols: ColumnDef[], widths: Partial<Record<ColumnKey, number>>): number {
  return 36 + 40 + 24 + cols.reduce((sum, c) => sum + (c.key === "name" ? (widths.name ?? c.min) : Math.max(c.min, widths[c.key] ?? c.width)), 0);
}

/**
 * Dragging the edge after column `i` by `delta` pixels (`w`: the columns' widths when the drag
 * began). The edge follows the pointer: the column it moves towards gives up the room, then the
 * ones past it in turn, each down to its minimum; the column on the other side gains it. The row
 * keeps its width, so nothing else moves. The name column flexes: its width isn't stored, the grid
 * gives it what the others leave, and it keeps the room it needs before `fitColumns` squeezes.
 */
export function resizeEdge(cols: ColumnDef[], i: number, w: number[], delta: number): Partial<Record<ColumnKey, number>> {
  const floor = (j: number) => (cols[j]!.key === "name" ? Math.max(cols[j]!.min, Math.min(w[j]!, NAME_ROOM)) : cols[j]!.min);
  const next = [...w];
  const giving = delta > 0 ? cols.map((_, j) => j).slice(i + 1) : cols.map((_, j) => j).slice(0, i + 1).reverse();
  let left = Math.abs(delta);
  for (const j of giving) {
    const take = Math.max(0, Math.min(left, next[j]! - floor(j)));
    next[j]! -= take;
    left -= take;
  }
  next[delta > 0 ? i : i + 1]! += Math.abs(delta) - left;
  return Object.fromEntries(cols.flatMap((c, j) => (c.key === "name" ? [] : [[c.key, Math.round(next[j]!)]])));
}

/** Columns that give way first when the list is too narrow for all of them. */
const GIVE_WAY: ColumnKey[] = ["description", "saveDir", "lastTry", "category", "added", "eta", "speed", "size", "status"];
/** The name keeps at least this much while other columns can still give way. */
const NAME_ROOM = 220;
/** Checkbox, actions and the row's side padding. */
const ROW_EXTRA = 36 + 40 + 24;

/**
 * The columns and widths that fit `available` pixels, so the list never scrolls sideways (a
 * touchpad's sideways swipe used to slide it and cut the names off). Columns first narrow
 * towards their minimum; when that would squeeze them past half their room, the least useful
 * ones give way (GIVE_WAY), the name and the progress last of all.
 */
export function fitColumns(
  cols: ColumnDef[],
  widths: Partial<Record<ColumnKey, number>>,
  available: number,
): { cols: ColumnDef[]; widths: Partial<Record<ColumnKey, number>> } {
  const want = (c: ColumnDef) => Math.max(c.min, widths[c.key] ?? c.width);
  const nameRoom = (list: ColumnDef[]) => {
    const name = list.find((c) => c.key === "name");
    return name ? Math.max(widths.name ?? name.min, NAME_ROOM) : 0;
  };
  const others = (list: ColumnDef[]) => list.filter((c) => c.key !== "name");
  const squeeze = (list: ColumnDef[]) => {
    const desired = ROW_EXTRA + nameRoom(list) + others(list).reduce((s, c) => s + want(c), 0);
    const slack = others(list).reduce((s, c) => s + want(c) - c.min, 0);
    return { deficit: desired - available, slack };
  };
  if (!(available > 0) || squeeze(cols).deficit <= 0) return { cols, widths };
  let list = cols;
  for (;;) {
    const { deficit, slack } = squeeze(list);
    if (deficit <= 0 || deficit <= slack / 2) break;
    const drop = GIVE_WAY.find((k) => list.some((c) => c.key === k));
    if (!drop) break;
    list = list.filter((c) => c.key !== drop);
  }
  const { deficit, slack } = squeeze(list);
  const k = deficit > 0 && slack > 0 ? Math.min(1, deficit / slack) : 0;
  const fitted: Partial<Record<ColumnKey, number>> = { ...widths };
  for (const c of others(list)) fitted[c.key] = Math.floor(want(c) - (want(c) - c.min) * k);
  // Still too wide (a very narrow window): the name gives up its extra room, down to its minimum.
  const name = list.find((c) => c.key === "name");
  if (name) {
    const rest = ROW_EXTRA + others(list).reduce((s, c) => s + (fitted[c.key] ?? c.min), 0);
    fitted.name = Math.max(name.min, Math.min(nameRoom(list), available - rest));
  }
  return { cols: list, widths: fitted };
}
