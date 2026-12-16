import { useLayoutEffect, useRef, useState } from "react";
import { RateField, Switch } from "../components/Controls";
import { IconButton } from "../components/IconButton";
import { useItemDetails } from "../components/useItemDetails";
import { ConnectionLanes, FileMap, FileTile, PeerLanes, PieceMap, ProgressBar, SpeedChart } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api, inTauri } from "../lib/api";
import { formatBytes, formatDuration, formatSpeed } from "../lib/format";
import { t, tr } from "../lib/i18n";
import { canPause, formatPct, progressOf, statusView, toggledSpeedLimit } from "../lib/present";
import { useApp } from "../lib/store";
import { attempt } from "../lib/ui";
import { formatRange, ltr } from "../lib/videoPart";
import { copyText, win } from "../lib/win";
import { uiZoom } from "../lib/zoom";

export default function DetailsWindow({ id }: { id: string }) {
  const item = useApp((s) => s.items[id]);
  const progress = useApp((s) => s.progress[id]);
  const settings = useApp((s) => s.settings);
  const details = useItemDetails(id, 500);
  const [pinned, setPinned] = useState(false);
  const [limitDraft, setLimitDraft] = useState<number | null>(null);
  // Like Windows Explorer's copy dialog: "Fewer details" keeps the progress and hides the
  // file map and the connections, and the window shrinks to fit.
  const kind = "progress";
  const [fewer, setFewerState] = useState(() => loadFewer(kind));
  const setFewer = (on: boolean) => {
    setFewerState(on);
    saveFewer(kind, on);
  };
  const [speedDetails, setSpeedDetailsState] = useState(() => readJson(SPEED_KEY)[kind] === true);
  const setSpeedDetails = (on: boolean) => {
    setSpeedDetailsState(on);
    writeJson(SPEED_KEY, kind, on);
  };
  // The state and an error banner change how tall the content is: fit the window again.
  const shape = `${useApp((s) => s.progress[id]?.status ?? s.items[id]?.status)}|${!!item?.error}|${limitDraft ?? item?.speedLimit}`;
  useFitDetails(kind, fewer, speedDetails, !!item, shape);

  if (!item)
    return (
      <WindowFrame kind={kind} title={t("Download details")}>
        <div className="wempty">
          <Icon name="info" size={22} />
          <p>{t("This download no longer exists.")}</p>
        </div>
      </WindowFrame>
    );

  const sv = statusView(item, progress);
  const p = progressOf(item, progress);
  const status = progress?.status ?? item.status;
  const segments = details?.segments ?? [];
  const active = segments.filter((s) => s.state === "active" && s.pos < s.end).length;
  const unit = item.kind === "hls" || item.kind === "dash" ? "segments" : "bytes";
  // A torrent has no segments: its pieces come from many peers at once (#176).
  const isTorrent = item.kind === "torrent";
  const torrent = details?.torrent;
  const pieces = torrent?.pieces;
  const history = details?.speedHistory.slice(-60) ?? [];
  const limit = limitDraft ?? item.speedLimit;
  const speed = progress?.speed ?? 0;
  const samples = history.length ? [...history.slice(0, -1), speed || history[history.length - 1]] : [];
  const avg = history.length ? history.reduce((a, b) => a + b, 0) / history.length : 0;

  const setLimit = (bps: number) => {
    setLimitDraft(bps);
    void attempt(api.updateItem(id, { speedLimit: bps }), t("Could not set the limit"));
  };

  return (
    <WindowFrame
      kind={kind}
      minimizable
      className={`details${fewer ? " details--fewer" : ""}`}
      icon={<Icon name={sv.icon} size={16} className={`text-${sv.tone === "neutral" ? "tertiary" : sv.tone}`} />}
      title={`${sv.label}${p.pct != null && status !== "completed" ? ` · ${Math.floor(p.pct)}%` : ""} · ${item.fileName}`}
      actions={
        <IconButton
          icon="pin"
          size={15}
          label={pinned ? t("Unpin from top") : t("Keep on top")}
          pressed={pinned}
          onClick={() => {
            setPinned(!pinned);
            void win.setAlwaysOnTop(!pinned);
          }}
        />
      }
    >
      <div className="hero">
        <FileTile item={item} size={44} thumbWidth={72} />
        <div className="grow">
          <div className="hero__name ellipsis" title={item.fileName}>
            {item.fileName}
          </div>
          <div className="hero__url">
            <Icon name="link" size={13} />
            <span className="ellipsis selectable">{item.finalUrl || item.url}</span>
            <button type="button" className="kv__copy" aria-label={t("Copy address")} data-tip={t("Copy address")} onClick={() => void copyText(item.url)}>
              <Icon name="copy" size={13} />
            </button>
          </div>
        </div>
        <span className={`badge badge--${sv.tone === "neutral" ? "" : sv.tone}`} data-tip={sv.detail}>
          {status === "downloading" ? <span className="status-dot status-dot--live" /> : <Icon name={sv.icon} size={12} strokeWidth={2} />}
          {sv.label}
        </span>
        {item.media?.section && <span className="badge">{t("Part {range}", { range: ltr(formatRange(item.media.section)) })}</span>}
        {item.resumable !== false && (
          <span className="badge badge--success">
            <Icon name="shield" size={12} strokeWidth={2} /> {t("Resumable")}
          </span>
        )}
      </div>

      <div className="meter">
        <div className="meter__row">
          <div className="pct tnum">
            {p.pct == null ? "—" : formatPct(p.pct).replace("%", "")}
            <small>%</small>
          </div>
          <div className="of tnum">
            {tr("{done} of {total}", { done: <b>{formatBytes(p.done)}</b>, total: formatBytes(p.total) })}
          </div>
          <div className="kpis">
            <div>
              <div className="kpi__k">{t("Speed")}</div>
              <div className="kpi__v tnum">{formatSpeed(speed)}</div>
            </div>
            <div>
              <div className="kpi__k">{t("Time left")}</div>
              <div className="kpi__v tnum">{status === "downloading" ? formatDuration(progress?.etaSecs) : "—"}</div>
            </div>
            {isTorrent ? (
              <div>
                <div className="kpi__k">{t("Peers")}</div>
                <div className="kpi__v tnum">
                  {torrent?.peers.length ?? progress?.connections ?? 0}
                  {torrent && (torrent.known ?? 0) > torrent.peers.length ? <small> ({torrent.known})</small> : null}
                </div>
              </div>
            ) : (
              <div>
                <div className="kpi__k">{t("Connections")}</div>
                <div className="kpi__v tnum">
                  {active}
                  <small> / {item.connections}</small>
                </div>
              </div>
            )}
          </div>
        </div>
        <ProgressBar value={p.fraction} state={sv.bar} size="thick" label={t("Progress")} />
        {!fewer && (
          <div className="map">
            <span>{t("File map")}</span>
            {isTorrent ? <PieceMap pieces={pieces} /> : <FileMap segments={segments} size={item.size ?? 0} unit={unit} />}
            <span className="tnum">{isTorrent ? (pieces ? t("Pieces {done} / {total}", { done: pieces.done, total: pieces.total }) : "—") : t("{count} segments", { count: segments.length })}</span>
          </div>
        )}
        {status === "failed" && item.error && (
          <div className="banner banner--danger">
            <Icon name="status-error" size={16} />
            <span>{item.error}</span>
          </div>
        )}
      </div>

      {!fewer && (
        <div className={`panel${speedDetails ? "" : " panel--single"}`}>
          <div className="panel__conn">
            <div className="ph">{isTorrent ? t("Peers") : t("Connections")}</div>
            {status === "completed" ? (
              <p className="lanes__empty">{t("Download complete.")}</p>
            ) : isTorrent ? (
              <PeerLanes peers={torrent?.peers ?? []} max={12} />
            ) : (
              <ConnectionLanes segments={segments} max={12} unit={unit} />
            )}
          </div>
          {speedDetails && (
            <div id="speed-details" className="panel__speed">
              <div className="ph">
                {t("Speed")} <span>{t("last 60 s")}</span>
              </div>
              <SpeedChart samples={samples} height={150} />
              <div className="sstats">
                <div className="sstat">
                  <div className="k">{t("Now")}</div>
                  <div className="v tnum">{formatSpeed(speed)}</div>
                </div>
                <div className="sstat">
                  <div className="k">{t("Average")}</div>
                  <div className="v tnum">{formatSpeed(avg)}</div>
                </div>
                <div className="sstat">
                  <div className="k">{t("Peak")}</div>
                  <div className="v tnum">{formatSpeed(Math.max(0, ...history))}</div>
                </div>
              </div>
            </div>
          )}
        </div>
      )}

      <footer className="dialog__footer">
        <div className="details__options">
          <button type="button" className="btn btn--ghost btn--sm details__more" aria-expanded={!fewer} onClick={() => setFewer(!fewer)}>
            <Icon name={fewer ? "chevron-down" : "chevron-up"} size={14} /> {fewer ? t("More details") : t("Fewer details")}
          </button>
          {!fewer && (
            <button type="button" className="btn btn--ghost btn--sm details__more" aria-expanded={speedDetails} aria-controls="speed-details" onClick={() => setSpeedDetails(!speedDetails)}>
              <Icon name={speedDetails ? "chevron-left" : "chevron-right"} size={14} /> {t("Speed Details")}
            </button>
          )}
          <label className="opt" data-tip={limit === 0 && settings?.downloads.speedLimiterEnabled ? t("Also shares the global {speed} limit (Settings → Speed & queues)", { speed: formatSpeed(settings.downloads.speedLimit) }) : undefined}>
            <Switch checked={limit > 0} label={t("Limit speed")} onChange={(on) => setLimit(toggledSpeedLimit(on, settings?.downloads.speedLimit))} />
            {t("Limit")}
            {limit === 0 && settings?.downloads.speedLimiterEnabled && <span className="text-tertiary"> {t("(global {speed} applies)", { speed: formatSpeed(settings.downloads.speedLimit) })}</span>}
          </label>
          {limit > 0 && <RateField value={limit} onCommit={setLimit} label={t("Speed limit")} width={120} />}
        </div>
        <div className="details__actions">
          {/* Cancel stops the download and closes the window, like other download managers (#224);
              the download stays in the list, to resume or delete it there. */}
          {status !== "completed" && (
            <button
              type="button"
              className="btn btn--ghost"
              data-tip={t("Stops the download and closes this window. It stays in the list, to resume or delete it there.")}
              onClick={async () => {
                if (canPause(status)) await attempt(api.pauseItems([id]), t("Could not pause"));
                void win.close();
              }}
            >
              {t("Cancel")}
            </button>
          )}
          <button type="button" className="btn" onClick={() => void attempt(api.revealItem(id), t("Could not open the folder"))}>
            <Icon name="folder-open" size={15} /> {t("Folder")}
          </button>
          {status === "completed" ? (
            <button type="button" className="btn btn--primary" onClick={() => void attempt(api.openItem(id), t("Could not open the file"))}>
              <Icon name="open-file" size={15} /> {t("Open")}
            </button>
          ) : canPause(status) ? (
            <button type="button" className="btn btn--primary" onClick={() => void attempt(api.pauseItems([id]), t("Could not pause"))}>
              <Icon name="pause" size={15} /> {t("Pause")}
            </button>
          ) : (
            <button type="button" className="btn btn--primary" onClick={() => void attempt(api.startItems([id]), t("Could not resume"))}>
              <Icon name="resume" size={15} /> {t("Resume")}
            </button>
          )}
        </div>
      </footer>
    </WindowFrame>
  );
}

const FEWER_KEY = "prism.details.fewer";
const SPEED_KEY = "prism.details.speed";
const HEIGHT_KEY = "prism.details.height";
/** The progress window's minimum height grows to make room for the speed chart. */
const FULL_MIN = { width: 640, connections: 340, speed: 480 };

function readJson(key: string): Record<string, unknown> {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(key) ?? "{}");
    return value !== null && typeof value === "object" && !Array.isArray(value) ? value as Record<string, unknown> : {};
  } catch {
    return {};
  }
}

function writeJson(key: string, kind: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify({ ...readJson(key), [kind]: value }));
  } catch {
    /* storage unavailable (private mode / preview) */
  }
}

function loadFewer(kind: string): boolean {
  return readJson(FEWER_KEY)[kind] === true;
}

function saveFewer(kind: string, on: boolean) {
  writeJson(FEWER_KEY, kind, on);
}

/** Fewer details: the window shrinks to its content and keeps its full height to grow back to. */
function useFitDetails(kind: string, fewer: boolean, speedDetails: boolean, ready: boolean, shape: string) {
  const zoom = useApp((s) => uiZoom(s.settings));
  // Keep the expanded height when collapsing, and restore it when expanding. Showing the
  // speed chart also raises the minimum height so its statistics stay above the footer.
  const was = useRef<{ fewer: boolean; speedDetails: boolean } | null>(null);
  useLayoutEffect(() => {
    if (!ready) return;
    const before = was.current;
    was.current = { fewer, speedDetails };
    const toFewer = fewer && before?.fewer === false;
    const toMore = !fewer && before?.fewer === true;
    const speedChanged = before !== null && before.speedDetails !== speedDetails;
    if (!fewer && !toMore && !speedChanged && !speedDetails) return;
    let saveExpandedHeight = toFewer;
    const fit = async () => {
      const frame = document.querySelector<HTMLElement>(".details");
      if (!frame) return;
      // The frame fills the window, so add up its parts instead of measuring the frame itself
      // (their margins are 0, except the footer's `auto`, which is only the leftover space).
      const content = [...frame.children].reduce((sum, el) => sum + (el as HTMLElement).offsetHeight, 0);
      const minW = FULL_MIN.width;
      const speedPanel = frame.querySelector<HTMLElement>(".panel__speed");
      // Wrapped controls and error messages take room from the chart. Allow its minimum
      // content height (including the statistics), plus the rest of the window.
      const panel = frame.querySelector<HTMLElement>(".panel");
      const chart = speedPanel?.querySelector<HTMLElement>(".chart");
      const speedHeight = speedPanel && chart ? speedPanel.scrollHeight - chart.offsetHeight + 100 + 2 : 0;
      const minH = speedDetails ? Math.max(FULL_MIN.speed, content - (panel?.offsetHeight ?? 0) + speedHeight) : FULL_MIN.connections;
      // The live desktop and website demo use same-origin frames for native windows.
      if (!inTauri) {
        const host = (window.frameElement as HTMLElement | null) ?? frame.closest<HTMLElement>(".preview-window");
        if (!host) return;
        const height = host.offsetHeight;
        host.style.minHeight = `${fewer ? content : minH}px`;
        if (fewer) {
          if (saveExpandedHeight && height > content + 1) writeJson(HEIGHT_KEY, kind, height);
          saveExpandedHeight = false;
          host.style.height = `${content}px`;
        } else {
          const saved = Number(readJson(HEIGHT_KEY)[kind]) || 0;
          host.style.height = `${Math.max(height, saved, minH)}px`;
        }
        return;
      }
      const { getCurrentWindow, LogicalSize } = await import("@tauri-apps/api/window");
      const w = getCurrentWindow();
      if (await w.isMaximized()) return;
      const [scale, inner] = await Promise.all([w.scaleFactor(), w.innerSize()]);
      const width = inner.width / scale;
      const height = inner.height / scale;
      if (fewer) {
        const target = Math.ceil(content * zoom);
        if (saveExpandedHeight && height > target + 1) writeJson(HEIGHT_KEY, kind, height);
        saveExpandedHeight = false;
        // Never wider than the window is: on a small screen it opened narrower than its minimum.
        await w.setMinSize(new LogicalSize(Math.min(minW * zoom, width), target));
        if (Math.abs(height - target) > 1) await w.setSize(new LogicalSize(width, target));
      } else {
        const saved = Number(readJson(HEIGHT_KEY)[kind]) || 0;
        const full = Math.max(height, saved, minH * zoom);
        await w.setMinSize(new LogicalSize(Math.min(minW * zoom, width), Math.min(minH * zoom, full)));
        if (full > height + 1) await w.setSize(new LogicalSize(width, full));
      }
    };
    const run = () => void fit().catch((e) => console.warn("details: could not fit the window", e));
    run();
    // A newly opened window may still get its remembered size back just after: fit it again.
    const later = window.setTimeout(run, 500);
    const observer = new ResizeObserver(run);
    document.querySelectorAll(".details .dialog__footer, .details .meter").forEach((el) => observer.observe(el));
    return () => {
      window.clearTimeout(later);
      observer.disconnect();
    };
  }, [kind, fewer, speedDetails, ready, zoom, shape]);
}
