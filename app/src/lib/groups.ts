// Groups in the download list. With "Group similar downloads" on, downloads with nearly the same
// name (the parts of an archive, one video saved as several files, "name (1).zip"...) show as one
// row that opens to show them; groups the user made (settings.appearance.customGroups) show the
// same way, whether or not that is on. Pure functions: the table builds its rows with `buildRows`.

import type { CustomGroup } from "./types";

/** A row of the download list: a download, or the head of a group of them. */
export type ListRow =
  | {
      kind: "item";
      key: string;
      id: string;
      /** The group it's shown in (an open one), if any. */
      group?: string;
    }
  | {
      kind: "group";
      key: string;
      /** Its downloads, in the list's order. */
      ids: string[];
      name: string;
      /** Made by the user, not found by name. */
      custom: boolean;
      open: boolean;
    };

/** A group row's key starts with this; download ids never do. */
export const GROUP_PREFIX = "group:";

export const isGroupKey = (key: string | null | undefined): boolean => !!key && key.startsWith(GROUP_PREFIX);

/** The key of the row of a group the user made. */
export const customGroupKey = (id: string): string => `${GROUP_PREFIX}c:${id}`;

/** The id of the user's group a row key is for, else null. */
export const customGroupId = (key: string): string | null => (key.startsWith(customGroupKey("")) ? key.slice(customGroupKey("").length) : null);

export interface RowOptions {
  /** Group downloads with nearly the same name. */
  similar: boolean;
  custom: readonly CustomGroup[];
  /** Keys of the groups shown open. */
  open: ReadonlySet<string>;
}

/** The list's rows for the downloads `ids` (in the list's order): each group shows where its
 *  first download would, followed by its downloads while it's open. */
export function buildRows(ids: readonly string[], nameOf: (id: string) => string, opts: RowOptions): ListRow[] {
  if (!opts.similar && !opts.custom.length) return ids.map((id) => ({ kind: "item", key: id, id }));
  const groupOf = new Map<string, string>();
  const customNames = new Map<string, string>();
  const shown = new Set(ids);
  for (const g of opts.custom) {
    const key = customGroupKey(g.id);
    customNames.set(key, g.name);
    for (const id of g.items) if (shown.has(id) && !groupOf.has(id)) groupOf.set(id, key);
  }
  if (opts.similar) {
    for (const [id, key] of similarGroups(ids.filter((id) => !groupOf.has(id)), nameOf)) groupOf.set(id, key);
  }
  const members = new Map<string, string[]>();
  for (const id of ids) {
    const key = groupOf.get(id);
    if (!key) continue;
    const list = members.get(key);
    if (list) list.push(id);
    else members.set(key, [id]);
  }
  const rows: ListRow[] = [];
  const placed = new Set<string>();
  for (const id of ids) {
    const key = groupOf.get(id);
    if (!key) {
      rows.push({ kind: "item", key: id, id });
      continue;
    }
    if (placed.has(key)) continue;
    placed.add(key);
    const list = members.get(key)!;
    const custom = customNames.has(key);
    const open = opts.open.has(key);
    const name = (custom && customNames.get(key)?.trim()) || groupLabel(list.map(nameOf));
    rows.push({ kind: "group", key, ids: list, name, custom, open });
    if (open) for (const m of list) rows.push({ kind: "item", key: m, id: m, group: key });
  }
  return rows;
}

// ---- finding similar names ----------------------------------------------------------------

/** "name (1)", "name[2]", "name - Copy (3)": a second copy of a file, saved by a browser or the
 *  file manager. */
const COPY_MARK = /(?:\s*[([]\d{1,3}[)\]]|\s*-\s*(?:copy|kopya|kopie|copie|copia)(?:\s*\(\d{1,3}\))?)+$/iu;
/** "name.part07", "name_cd2", "name disc 1": one part of a set. */
const PART_MARK = /[\s._-]*(?:part|pt|cd|disc|disk)[\s._-]?\d{1,4}$/iu;

/** A file name without its extension, copy number and part number: what the parts of a set
 *  have in common, as written. */
export function nameStem(fileName: string): string {
  let base = fileName.trim();
  const ext = /^(.+?)\.([a-z0-9]{1,5})$/iu.exec(base);
  let kind = "";
  if (ext) {
    base = ext[1];
    kind = ext[2].toLowerCase();
  }
  base = base.replace(COPY_MARK, "");
  // The volumes of a split archive: "name.7z.001", "name.zip.002", "name.r00", "name.z01".
  if (/^\d{3}$/.test(kind) || /^[rz]\d{2}$/.test(kind)) base = base.replace(/\.(?:7z|zip|rar|tar)$/iu, "");
  // yt-dlp keeps a video's picture and sound in "title.f137.mp4" and "title.f251.webm" before it
  // joins them.
  base = base.replace(/\.f\d{2,4}$/iu, "");
  base = base.replace(PART_MARK, "");
  return base.trim() || fileName.trim();
}

const tokenCache = new Map<string, string[]>();

/** The words of a file name's stem, in lower case, with every run of digits as "#": so the
 *  parts, episodes or versions of one thing have the same words. */
export function nameTokens(fileName: string): string[] {
  let tokens = tokenCache.get(fileName);
  if (!tokens) {
    tokens = nameStem(fileName)
      .toLowerCase()
      .split(/[^\p{L}\p{N}]+/u)
      .filter(Boolean)
      .map((w) => w.replace(/\p{N}+/gu, "#"));
    if (tokenCache.size > 50_000) tokenCache.clear();
    tokenCache.set(fileName, tokens);
  }
  return tokens;
}

const letters = (words: readonly string[]) => words.reduce((n, w) => n + (w.match(/\p{L}/gu)?.length ?? 0), 0);

/** Whether two names (as `nameTokens`) belong to one group: the same words, with a few letters
 *  among them; or the same first words, at least four and most of the shorter name. */
export function similarNames(a: readonly string[], b: readonly string[]): boolean {
  let common = 0;
  while (common < a.length && common < b.length && a[common] === b[common]) common++;
  if (common === a.length && common === b.length) return letters(a) >= 3;
  if (common < 4 || common < 0.7 * Math.min(a.length, b.length)) return false;
  return letters(a.slice(0, common)) >= 6;
}

/** Downloads among `ids` whose names are similar enough to group, each with its group's key.
 *  Sorted by their words, the names of a group come one after another: each run of names
 *  similar to the run's first one is a group, when it has two or more. */
export function similarGroups(ids: readonly string[], nameOf: (id: string) => string): Map<string, string> {
  const entries = ids.map((id) => {
    const words = nameTokens(nameOf(id));
    return { id, words, sort: words.join("\u0001") };
  });
  entries.sort((a, b) => (a.sort < b.sort ? -1 : a.sort > b.sort ? 1 : 0));
  const out = new Map<string, string>();
  let first: (typeof entries)[number] | null = null;
  let run: string[] = [];
  const close = () => {
    if (first && run.length > 1) for (const id of run) out.set(id, `${GROUP_PREFIX}a:${first.sort}`);
  };
  for (const e of entries) {
    if (first && similarNames(first.words, e.words)) {
      run.push(e.id);
      continue;
    }
    close();
    first = e;
    run = [e.id];
  }
  close();
  return out;
}

const isWordChar = (c: string | undefined) => !!c && /[\p{L}\p{N}]/u.test(c);

/** A group's name, from its files' names: the start they share ("Big_Archive" for
 *  "Big_Archive.part01.rar", "Big_Archive.part02.rar"...), else the shortest of them. */
export function groupLabel(fileNames: readonly string[]): string {
  if (!fileNames.length) return "";
  const stems = fileNames.map(nameStem);
  const shortest = stems.reduce((a, b) => (b.length < a.length ? b : a));
  const lower = stems.map((s) => s.toLowerCase());
  let n = 0;
  while (n < shortest.length && lower.every((s) => s[n] === lower[0][n])) n++;
  let label = shortest.slice(0, n);
  // Cut in the middle of a word or number ("episode-21" of 212 and 213): leave that word out.
  if (isWordChar(label[n - 1]) && stems.some((s) => isWordChar(s[n]))) label = label.replace(/[\p{L}\p{N}]+$/u, "");
  label = label.replace(/[\s._\-–—([{,;:+]+$/u, "").trim();
  return label.length >= 3 && label.length >= 0.4 * shortest.length ? label : shortest;
}

// ---- selection ------------------------------------------------------------------------------

/** Whether a row shows as selected: a download when it is, a group when all of it is. */
export function rowSelected(row: ListRow, selected: ReadonlySet<string>): boolean {
  return row.kind === "item" ? selected.has(row.id) : row.ids.length > 0 && row.ids.every((id) => selected.has(id));
}

/** The downloads the rows `keys` stand for, in that order: a group's row stands for all of it. */
export function rowItems(rows: readonly ListRow[], keys: readonly string[]): string[] {
  const byKey = new Map(rows.map((r) => [r.key, r]));
  const out = new Set<string>();
  for (const key of keys) {
    const row = byKey.get(key);
    if (row?.kind === "group") row.ids.forEach((id) => out.add(id));
    else if (row) out.add(row.id);
  }
  return [...out];
}

/** The selected downloads as rows, in the order they were selected (the list's selection logic
 *  works on rows): a closed group's row when all of it is selected. `focus`, the row the keyboard
 *  is on, goes last (an open group's row too, while all of it is selected), so arrow keys go on
 *  from it. Selected downloads no row stands for (part of a closed group) are left out. */
export function rowSelection(rows: readonly ListRow[], selection: readonly string[], focus?: string | null): string[] {
  const selected = new Set(selection);
  const shownBy = new Map<string, string>();
  for (const r of rows) {
    if (r.kind === "item") shownBy.set(r.id, r.key);
    else if (!r.open && rowSelected(r, selected)) r.ids.forEach((id) => shownBy.set(id, r.key));
  }
  const out: string[] = [];
  const seen = new Set<string>();
  for (const id of selection) {
    const key = shownBy.get(id);
    if (key && !seen.has(key)) {
      seen.add(key);
      out.push(key);
    }
  }
  if (focus) {
    const row = rows.find((r) => r.key === focus);
    if (row && rowSelected(row, selected)) return [...out.filter((k) => k !== focus), focus];
  }
  return out;
}

// ---- groups the user made ---------------------------------------------------------------------

/** A new group's id. */
export const newGroupId = (): string => `g${Date.now().toString(36)}${Math.random().toString(36).slice(2, 6)}`;

/** The user's groups after putting `ids` into `target` (a new group, or one of them), out of the
 *  others; groups left empty go. */
export function putInGroup(groups: readonly CustomGroup[], ids: readonly string[], target: CustomGroup): CustomGroup[] {
  const moving = new Set(ids);
  const updated = { ...target, items: [...target.items.filter((id) => !moving.has(id)), ...moving] };
  const out = groups
    .map((g) => (g.id === target.id ? updated : { ...g, items: g.items.filter((id) => !moving.has(id)) }))
    .filter((g) => g.items.length > 0);
  return groups.some((g) => g.id === target.id) ? out : [...out, updated];
}

/** The user's groups with `ids` taken out; groups left empty go. */
export function removeFromGroups(groups: readonly CustomGroup[], ids: readonly string[]): CustomGroup[] {
  const out = new Set(ids);
  return groups.map((g) => ({ ...g, items: g.items.filter((id) => !out.has(id)) })).filter((g) => g.items.length > 0);
}

/** The user's groups without downloads that are gone from Prism; groups left empty go. */
export function pruneGroups(groups: readonly CustomGroup[], exists: (id: string) => boolean): CustomGroup[] {
  return groups.map((g) => ({ ...g, items: g.items.filter(exists) })).filter((g) => g.items.length > 0);
}
