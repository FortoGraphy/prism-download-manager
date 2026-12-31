import { type ReactNode, useEffect, useRef, useState } from "react";
import { IconButton } from "../components/IconButton";
import { useItemDetails } from "../components/useItemDetails";
import { ConnectionLanes, FileMap, PeerLanes, PieceMap, SpeedChart } from "../components/Visuals";
import { Icon } from "../design/icons";
import { actions } from "../lib/actions";
import { formatBytes, formatClock, formatDate, formatDuration, formatSpeed } from "../lib/format";
import { t, tk } from "../lib/i18n";
import { fullPath } from "../lib/paths";
import { connectionsUnknown, displayName, progressOf, statusView } from "../lib/present";
import { Ring } from "../lib/ring";
import { useApp, useCategoriesShown } from "../lib/store";
import { activeTab, type PaneTab, paneTabs } from "../lib/torrent";
import type { ItemDetails } from "../lib/types";
import { openUrl } from "../lib/links";
import { attempt, useUi } from "../lib/ui";
import { formatRange, ltr } from "../lib/videoPart";
import { copyText } from "../lib/win";
import { FilesTab, PiecesTab } from "./TorrentTabs";

const TABS: Record<PaneTab, string> = {
  files: tk("Files"),
  pieces: tk("Pieces"),
  connections: tk("Connections"),
  speed: tk("Speed"),
  info: tk("Info"),
};

/** Collapsible pane under the list showing the focused download (C-style engineering view). */
export function BottomPane() {
  const open = useUi((s) => s.bottomOpen);
  const picked = useUi((s) => s.bottomTab);
  const height = useUi((s) => s.bottomHeight);
  const focus = useApp((s) => s.selection[s.selection.length - 1] ?? null);
  const item = useApp((s) => (focus ? s.items[focus] : undefined));
  const details = useItemDetails(item && item.status !== "completed" ? focus : null, 500, open);

  const startResize = (e: React.PointerEvent) => {
    e.preventDefault();
    const y0 = e.clientY;
    const h0 = height;
    const max = Math.max(180, window.innerHeight - 320);
    const move = (ev: PointerEvent) => useUi.getState().setBottom({ bottomHeight: Math.min(max, Math.max(150, h0 - (ev.clientY - y0))) });
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      document.body.classList.remove("is-resizing-v");
    };
    document.body.classList.add("is-resizing-v");
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  // The pane only appears for a selection; with nothing selected the list gets the room.
  if (!open || !item) return null;
  const tab = activeTab(item.kind, picked);
  return (
    <section className="pane" aria-label={t("Selected download")}>
      <div className="pane__resize" onPointerDown={startResize} aria-hidden="true" />
      <div className="pane__tabs" role="tablist">
        {paneTabs(item.kind).map((x) => (
          <button key={x} type="button" role="tab" aria-selected={tab === x} className={`pane__tab${tab === x ? " on" : ""}`} onClick={() => useUi.getState().setBottom({ bottomTab: x })}>
            {x === "connections" && item.kind === "torrent" ? t("Peers") : t(TABS[x])}
          </button>
        ))}
        <span className="spacer" />
        <span className="pane__file">
          <span className="ellipsis">{item.fileName}</span>
          {details?.torrent ? (
            <span className="badge badge--accent">
              {t("Peers")} {details.torrent.peers.length}
              {(details.torrent.known ?? 0) > details.torrent.peers.length ? ` (${details.torrent.known})` : ""}
            </span>
          ) : details?.segments.length ? (
            <span className="badge badge--accent">{t("{count} conn", { count: details.segments.filter((s) => s.state === "active").length })}</span>
          ) : null}
        </span>
        <IconButton icon="external" size={15} label={t("Open details window")} onClick={() => actions.details(item.id)} />
        <IconButton icon="chevron-down" size={15} label={t("Hide pane")} onClick={() => useUi.getState().setBottom({ bottomOpen: false })} />
      </div>
      <div className="pane__body">
        {tab === "files" ? (
          <FilesTab key={item.id} item={item} />
        ) : tab === "pieces" ? (
          <PiecesTab key={item.id} item={item} />
        ) : tab === "connections" ? (
          <ConnectionsTab details={details} done={item.status === "completed"} />
        ) : tab === "speed" ? (
          <SpeedTab details={details} id={item.id} />
        ) : (
          <InfoTab id={item.id} />
        )}
      </div>
    </section>
  );
}

function ConnectionsTab({ details, done }: { details: ItemDetails | null; done: boolean }) {
  if (done) return <p className="pane__hint">{t("Download complete — no open connections.")}</p>;
  if (!details) return <p className="pane__hint">{t("Loading…")}</p>;
  // A torrent has no segments: its pieces come from many peers at once (#176).
  if (details.item.kind === "torrent") {
    const pieces = details.torrent?.pieces;
    return (
      <div className="pane__conn">
        <div className="pane__map">
          <span>{t("File map")}</span>
          <PieceMap pieces={pieces} />
          <span className="tnum">{pieces ? t("Pieces {done} / {total}", { done: pieces.done, total: pieces.total }) : "—"}</span>
        </div>
        <PeerLanes peers={details.torrent?.peers ?? []} max={24} />
      </div>
    );
  }
  const size = details.item.size ?? 0;
  const unit = details.item.kind === "hls" || details.item.kind === "dash" ? "segments" : "bytes";
  const unknown = connectionsUnknown(details.item.kind, details.progress?.status ?? details.item.status, details.segments);
  return (
    <div className="pane__conn">
      <div className="pane__map">
        <span>{t("File map")}</span>
        <FileMap segments={details.segments} size={size} unit={unit} />
        <span className="tnum">{unknown ? "—" : t("{count} segments", { count: details.segments.length })}</span>
      </div>
      {unknown ? <p className="lanes__empty">{t("Connection details aren't available for this video.")}</p> : <ConnectionLanes segments={details.segments} unit={unit} />}
    </div>
  );
}

function SpeedTab({ details, id }: { details: ItemDetails | null; id: string }) {
  const progress = useApp((s) => s.progress[id]);
  const ring = useRef(new Ring(120));
  const [, force] = useState(0);
  // Seed with the core's history, then append live progress samples.
  useEffect(() => {
    ring.current = new Ring(120);
  }, [id]);
  useEffect(() => {
    if (details && ring.current.size === 0) details.speedHistory.slice(-120).forEach((v) => ring.current.push(v));
  }, [details]);
  useEffect(() => {
    if (progress) {
      ring.current.push(progress.speed);
      force((n) => n + 1);
    }
  }, [progress]);
  const samples = ring.current.values();
  const avg = samples.length ? samples.reduce((a, b) => a + b, 0) / samples.length : 0;
  return (
    <div className="pane__speed">
      <SpeedChart samples={samples} height={140} />
      <div className="sstats">
        <Stat k={t("Now")} v={formatSpeed(progress?.speed)} />
        <Stat k={t("Average")} v={formatSpeed(avg)} />
        <Stat k={t("Peak")} v={formatSpeed(ring.current.max())} />
        <Stat k={t("Time left")} v={formatDuration(progress?.etaSecs)} />
      </div>
    </div>
  );
}

const Stat = ({ k, v }: { k: string; v: ReactNode }) => (
  <div className="sstat">
    <div className="k">{k}</div>
    <div className="v tnum">{v}</div>
  </div>
);

function InfoTab({ id }: { id: string }) {
  const item = useApp((s) => s.items[id]);
  const progress = useApp((s) => s.progress[id]);
  const cat = useApp((s) => s.categories.find((c) => c.id === item?.category)?.name);
  const queue = useApp((s) => s.queues.find((q) => q.id === item?.queueId)?.name);
  const showCats = useCategoriesShown();
  if (!item) return null;
  const p = progressOf(item, progress);
  // [label, value, text to copy, the value is a web page to open (#224)]
  // A file from another device (Prism Send) has no address, resume or queue of its own.
  const received = item.kind === "received";
  const took = !received && item.finishedAt && item.lastTryAt ? (item.finishedAt - item.lastTryAt) / 1000 : 0;
  const rows: [string, ReactNode, string?, boolean?][] = [
    ...(received ? ([[t("Received from"), item.media?.title ?? "—"]] as [string, ReactNode][]) : ([[t("Address"), item.url, item.url]] as [string, ReactNode, string][])),
    ...(item.finalUrl && item.finalUrl !== item.url ? ([[t("Final address"), item.finalUrl, item.finalUrl]] as [string, ReactNode, string][]) : []),
    // The page the download came from (#224).
    ...(item.referer && item.referer !== item.url ? ([[t("Source page"), item.referer, item.referer, true]] as [string, ReactNode, string, boolean][]) : []),
    [t("Saved to"), fullPath(item.saveDir, item.fileName), fullPath(item.saveDir, item.fileName)],
    ...(item.media?.section
      ? ([[t("Part of the video"), `${ltr(formatRange(item.media.section))} · ${formatClock(item.media.section.end - item.media.section.start)}`]] as [string, ReactNode][])
      : []),
    [t("Status"), statusView(item, progress).detail],
    [t("Size"), t("{done} of {total}", { done: formatBytes(p.done), total: formatBytes(p.total) })],
    ...(received ? [] : ([[t("Resume"), item.resumable === false ? t("Not supported — restarts from zero") : item.resumable ? t("Supported") : t("Unknown")]] as [string, ReactNode][])),
    ...(showCats ? ([[t("Category"), displayName(cat ?? item.category)]] as [string, ReactNode][]) : []),
    ...(received
      ? []
      : ([
          [t("Queue"), queue ? displayName(queue) : "—"],
          [t("Connections"), String(item.connections)],
          [t("Speed limit"), item.speedLimit ? `${formatBytes(item.speedLimit)}/s` : t("None")],
        ] as [string, ReactNode][])),
    [t("Added"), formatDate(item.addedAt)],
    [t("Finished"), formatDate(item.finishedAt)],
    // Counted from when it was last started, as in the Download complete window (#404).
    ...(took > 0 ? ([[t("Download time"), formatDuration(took)]] as [string, ReactNode][]) : []),
    [t("Checksum"), item.checksum || "—"],
    ...(item.description ? ([[t("Description"), item.description]] as [string, ReactNode][]) : []),
  ];
  return (
    <dl className="kv">
      {rows.map(([k, v, copy, page]) => (
        <div key={k} className="kv__row">
          <dt>{k}</dt>
          <dd className={copy ? "t-mono selectable" : "selectable"}>
            {v}
            {page && copy && /^https?:\/\//i.test(copy) && (
              <button type="button" className="kv__copy" aria-label={t("Open in browser")} data-tip={t("Open in browser")} onClick={() => void attempt(openUrl(copy))}>
                <Icon name="external" size={13} />
              </button>
            )}
            {copy && (
              <button type="button" className="kv__copy" aria-label={t("Copy {field}", { field: k })} data-tip={t("Copy")} onClick={() => void copyText(copy)}>
                <Icon name="copy" size={13} />
              </button>
            )}
          </dd>
        </div>
      ))}
    </dl>
  );
}
