// The details pane's Files and Pieces tabs of a torrent.

import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Select } from "../components/Controls";
import { useTorrentContents } from "../components/useTorrentContents";
import { ProgressBar } from "../components/Visuals";
import { Icon } from "../design/icons";
import { api } from "../lib/api";
import { formatBytes } from "../lib/format";
import { t } from "../lib/i18n";
import { fileVisual } from "../lib/present";
import { nodePriority, nodeProgress, PRIORITIES, squareLevel, treeRows, wholePercent } from "../lib/torrent";
import { buildTree, type TreeNode } from "../lib/tree";
import type { DownloadItem, TorrentContents, TorrentPieces, TorrentPriority } from "../lib/types";
import { attempt } from "../lib/ui";

const ROW = 32;

/** Files and pieces only change while the torrent runs. */
const pollMs = (item: DownloadItem) => (item.status === "downloading" || item.status === "connecting" ? 1000 : 3000);

const Hint = ({ contents }: { contents: TorrentContents | null }) => <p className="pane__hint">{contents && !contents.files.length ? t("Reading metadata…") : t("Loading…")}</p>;

export function FilesTab({ item }: { item: DownloadItem }) {
  const [contents, read] = useTorrentContents(item.id, pollMs(item));
  const [open, setOpen] = useState<Set<string> | null>(null);
  const list = contents?.files;
  const files = useMemo(() => new Map((list ?? []).map((f) => [f.index, f])), [list]);
  // The names and sizes stay the same: the tree is built again only for other files.
  const shape = list?.map((f) => f.path).join("\n");
  // biome-ignore lint/correctness/useExhaustiveDependencies: `shape` stands for the list
  const root = useMemo(() => buildTree(list ?? []), [shape]);
  const folders = useMemo(() => new Set(root.children.filter((c) => c.children.length).slice(0, 3).map((c) => c.path)), [root]);
  const opened = open ?? folders;
  const rows = useMemo(() => treeRows(root, opened), [root, opened]);
  const box = useRef<HTMLDivElement>(null);
  const [scroller, setScroller] = useState<HTMLElement | null>(null);
  const ready = !!list?.length;
  useEffect(() => setScroller(ready ? (box.current?.closest<HTMLElement>(".pane__body") ?? null) : null), [ready]);
  const virtual = useVirtualizer({ count: rows.length, getScrollElement: () => scroller, estimateSize: () => ROW, overscan: 8, getItemKey: (i) => rows[i].node.path });

  if (!ready) return <Hint contents={contents} />;

  const toggle = (node: TreeNode) => {
    const next = new Set(opened);
    if (!next.delete(node.path)) next.add(node.path);
    setOpen(next);
  };
  const setPriority = async (node: TreeNode, priority: TorrentPriority) => {
    await attempt(api.setTorrentPriority(item.id, node.files, priority), t("Could not change the download"));
    await read();
  };

  return (
    <div ref={box} className="ctfiles" role="tree" aria-label={t("Files")} style={{ height: virtual.getTotalSize() }}>
      {virtual.getVirtualItems().map((v) => {
        const { node, depth } = rows[v.index];
        const folder = node.children.length > 0;
        const isOpen = folder && opened.has(node.path);
        const priority = nodePriority(node, files);
        const share = nodeProgress(node, files);
        const options = PRIORITIES.map((p) => ({ value: p.value as TorrentPriority | "mixed", label: t(p.label) }));
        return (
          <div
            key={v.key}
            role="treeitem"
            aria-level={depth + 1}
            aria-expanded={folder ? isOpen : undefined}
            className="ctfile"
            data-skip={priority === "skip"}
            style={{ transform: `translateY(${v.start}px)`, paddingInlineStart: depth * 18 }}
          >
            {folder ? (
              <button type="button" className="trow__twist" aria-label={isOpen ? t("Collapse") : t("Expand")} aria-expanded={isOpen} onClick={() => toggle(node)}>
                <Icon name={isOpen ? "chevron-down" : "chevron-right"} size={13} strokeWidth={2.2} />
              </button>
            ) : (
              <span className="trow__twist" />
            )}
            <Icon name={folder ? "folder" : fileVisual({ fileName: node.name, kind: "http", category: "" }).icon} size={15} className="text-tertiary" />
            <span className="ellipsis" title={node.name}>
              {node.name}
            </span>
            <span className="ctfile__size tnum">{formatBytes(node.size)}</span>
            <ProgressBar size="thin" value={share ?? 0} state={share === 1 ? "completed" : item.status === "downloading" && priority !== "skip" ? "active" : "paused"} label={node.name} />
            <span className="ctfile__pct tnum">{share == null ? "—" : `${wholePercent(share)}%`}</span>
            <Select
              className="ctfile__prio"
              label={t("Priority of {name}", { name: node.name })}
              value={priority}
              options={options}
              fallback={t("Mixed")}
              onChange={(p) => p !== "mixed" && void setPriority(node, p)}
            />
          </div>
        );
      })}
    </div>
  );
}

export function PiecesTab({ item }: { item: DownloadItem }) {
  const [contents] = useTorrentContents(item.id, pollMs(item));
  const pieces = contents?.pieces;
  if (item.status === "completed") return <p className="pane__hint">{t("Download complete — all pieces are in.")}</p>;
  if (!pieces?.total) return <Hint contents={contents} />;
  const each = Math.ceil(pieces.total / pieces.map.length);
  return (
    <div className="tpieces">
      <div className="tpieces__head tnum">
        <span>{t("Pieces {done} / {total}", { done: pieces.done, total: pieces.total })}</span>
        <span>
          {t("Piece size")}: {formatBytes(pieces.pieceSize ?? 0)}
        </span>
        {each > 1 && (
          <span>
            {t("Pieces per square")}: {each}
          </span>
        )}
      </div>
      <PieceGrid pieces={pieces} />
    </div>
  );
}

/** A square for each piece (or for a few, in a large torrent), in order. */
export function PieceGrid({ pieces }: { pieces: TorrentPieces }) {
  return <Squares levels={pieces.map.map(squareLevel).join("")} label={t("Pieces {done} / {total}", { done: pieces.done, total: pieces.total })} />;
}

const Squares = memo(function Squares({ levels, label }: { levels: string; label: string }) {
  return (
    <div className="tgrid" role="img" aria-label={label}>
      {[...levels].map((level, i) => (
        <i key={i} data-level={level} />
      ))}
    </div>
  );
});
