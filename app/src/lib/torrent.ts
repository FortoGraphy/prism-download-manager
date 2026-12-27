// The Files and Pieces tabs of a torrent in the details pane: which tabs a download has, and what
// a folder's row says about the files in it.

import { tk } from "./i18n";
import type { TreeNode } from "./tree";
import type { ItemKind, TorrentContentFile, TorrentPriority } from "./types";

export type PaneTab = "files" | "pieces" | "connections" | "speed" | "info";

const COMMON: PaneTab[] = ["connections", "speed", "info"];

export const paneTabs = (kind: ItemKind): PaneTab[] => (kind === "torrent" ? ["files", "pieces", ...COMMON] : COMMON);

/** The tab to show for a download: the one picked last, when this kind of download has it. */
export const activeTab = (kind: ItemKind, picked: PaneTab): PaneTab => (paneTabs(kind).includes(picked) ? picked : "connections");

export const PRIORITIES: { value: TorrentPriority; label: string }[] = [
  { value: "high", label: tk("High priority") },
  { value: "normal", label: tk("Normal priority") },
  { value: "low", label: tk("Low priority") },
  { value: "skip", label: tk("Skip") },
];

export type ContentFiles = Map<number, TorrentContentFile>;

/** The priority of a file, or the one all files of a folder have. */
export function nodePriority(node: TreeNode, files: ContentFiles): TorrentPriority | "mixed" {
  const first = files.get(node.files[0])?.priority ?? "normal";
  return node.files.every((i) => files.get(i)?.priority === first) ? first : "mixed";
}

/** The share (0..1) of a file or folder that is in; skipped files don't hold a folder back.
 *  Null while it isn't known. */
export function nodeProgress(node: TreeNode, files: ContentFiles): number | null {
  const all = node.files.flatMap((i) => files.get(i) ?? []);
  const wanted = all.filter((f) => f.priority !== "skip");
  let done = 0;
  let size = 0;
  for (const f of wanted.length ? wanted : all) {
    if (f.downloaded == null) return null;
    done += f.downloaded;
    size += f.size;
  }
  return size ? done / size : 1;
}

/** Whole percent, 100 only when everything is in. */
export const wholePercent = (share: number): number => Math.floor(share * 100 + 1e-9);

export interface TreeRow {
  node: TreeNode;
  depth: number;
}

/** The rows of a file tree with these folders open. */
export function treeRows(root: TreeNode, open: Set<string>, depth = 0): TreeRow[] {
  return root.children.flatMap((node) => [{ node, depth }, ...(node.children.length && open.has(node.path) ? treeRows(node, open, depth + 1) : [])]);
}

/** How full a square of the piece grid is: 0 empty, 1-3 partly (it stands for several pieces), 4 full. */
export const squareLevel = (share: number): number => (share >= 1 ? 4 : share <= 0 ? 0 : Math.min(3, Math.max(1, Math.round(share * 4))));
