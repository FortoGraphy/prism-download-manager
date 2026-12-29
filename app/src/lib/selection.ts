// Pure list-selection logic (click / Ctrl / Shift / keyboard), shared by the table.

export interface SelectionState {
  selection: string[];
  anchor: string | null;
}

export interface ClickModifiers {
  ctrl?: boolean;
  shift?: boolean;
}

/** Selection after clicking `id` in the ordered list `order`. */
export function clickSelect(order: string[], state: SelectionState, id: string, mods: ClickModifiers = {}): SelectionState {
  if (mods.shift && state.anchor && order.includes(state.anchor)) {
    const a = order.indexOf(state.anchor);
    const b = order.indexOf(id);
    const [lo, hi] = a < b ? [a, b] : [b, a];
    const range = order.slice(lo, hi + 1);
    const selection = mods.ctrl ? Array.from(new Set([...state.selection, ...range])) : range;
    return { selection, anchor: state.anchor };
  }
  if (mods.ctrl) {
    const has = state.selection.includes(id);
    return { selection: has ? state.selection.filter((s) => s !== id) : [...state.selection, id], anchor: id };
  }
  return { selection: [id], anchor: id };
}

/** Selection while dragging across the rows from index `from` to index `to` (#208): the rows in
 *  between, the one under the pointer last; with Ctrl (`base`) added to what was selected. */
export function dragSelect(order: string[], base: string[], from: number, to: number): SelectionState {
  const last = order.length - 1;
  const a = Math.max(0, Math.min(last, from));
  const b = Math.max(0, Math.min(last, to));
  const step = a <= b ? 1 : -1;
  const range: string[] = [];
  for (let i = a; i !== b + step; i += step) range.push(order[i]);
  const picked = new Set(range);
  return { selection: [...base.filter((id) => !picked.has(id)), ...range], anchor: order[a] ?? null };
}

export type MoveKey = "up" | "down" | "home" | "end" | "pageUp" | "pageDown";

/** Keyboard navigation. `page` = rows per page. Shift extends from the anchor. */
export function moveSelect(order: string[], state: SelectionState, key: MoveKey, shift = false, page = 10): SelectionState {
  if (!order.length) return { selection: [], anchor: null };
  const focus = state.selection.length ? state.selection[state.selection.length - 1] : null;
  const cur = focus ? order.indexOf(focus) : -1;
  let next: number;
  switch (key) {
    case "up":
      next = cur <= 0 ? 0 : cur - 1;
      break;
    case "down":
      next = cur < 0 ? 0 : Math.min(order.length - 1, cur + 1);
      break;
    case "home":
      next = 0;
      break;
    case "end":
      next = order.length - 1;
      break;
    case "pageUp":
      next = Math.max(0, cur - page);
      break;
    case "pageDown":
      next = Math.min(order.length - 1, Math.max(0, cur) + page);
      break;
  }
  const id = order[next];
  if (shift) {
    const anchor = state.anchor && order.includes(state.anchor) ? state.anchor : id;
    const a = order.indexOf(anchor);
    const [lo, hi] = a < next ? [a, next] : [next, a];
    const range = order.slice(lo, hi + 1);
    // keep the moving end last so the next keypress continues from it
    return { selection: [...range.filter((x) => x !== id), id], anchor };
  }
  return { selection: [id], anchor: id };
}

/** Turns `id` on or off, and with `from` (the row clicked before, with Shift held) everything
 *  between the two as well, to the state `id` gets. */
export function toggleRange(ids: readonly string[], checked: ReadonlySet<string>, id: string, from: string | null): Set<string> {
  const next = new Set(checked);
  const at = ids.indexOf(id);
  const start = from === null ? -1 : ids.indexOf(from);
  const range = at < 0 || start < 0 ? [id] : ids.slice(Math.min(at, start), Math.max(at, start) + 1);
  const on = !checked.has(id);
  for (const x of range) {
    if (on) next.add(x);
    else next.delete(x);
  }
  return next;
}
