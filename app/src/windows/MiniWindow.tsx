import { useLayoutEffect } from "react";
import { useShallow } from "zustand/react/shallow";
import { FileTile, ProgressBar } from "../components/Visuals";
import { WindowFrame } from "../components/WindowFrame";
import { Icon } from "../design/icons";
import { api, inTauri } from "../lib/api";
import { useThrottledStore } from "../lib/asleep";
import { formatDuration } from "../lib/format";
import { useSpeedFormatter } from "../lib/speedDisplay";
import { t } from "../lib/i18n";
import { formatPct, progressOf, statusView } from "../lib/present";
import { isActive, useApp } from "../lib/store";
import { attempt } from "../lib/ui";
import { windowScale } from "../lib/zoom";

/** Always-on-top glass strip with the active downloads; click opens the main window. */
export default function MiniWindow() {
  const formatSpeed = useSpeedFormatter();
  const ids = useApp(useShallow((s) => Object.values(s.items).filter((i) => !i.trashed && (isActive(s.progress[i.id]?.status ?? i.status) || i.status === "queued")).sort((a, b) => a.position - b.position).map((i) => i.id)));
  // Twice a second is plenty for a window that stays on top while downloads run (#396).
  const speed = useThrottledStore(useApp, (s) => Object.values(s.progress).reduce((sum, p) => sum + (p.speed || 0), 0), 500);
  const show = () => void attempt(api.showMain());
  useFitHeight(Math.min(ids.length, 6));
  return (
    <WindowFrame
      kind="mini"
      className="mini blur-xl"
      title={
        <span className="mini__title">
          <Icon name="arrow-down" size={12} strokeWidth={2.4} className="text-accent" />
          <b className="tnum">{formatSpeed(speed, true)}</b>
          <span className="text-tertiary">· {t("{count} in progress", { count: ids.length })}</span>
        </span>
      }
      onClose={() => void attempt(api.toggleMini())}
    >
      <div className="mini__list">
        {ids.length ? ids.slice(0, 6).map((id) => <MiniRow key={id} id={id} onOpen={show} />) : (
          <button type="button" className="mini__idle" onClick={show}>
            <Icon name="status-completed" size={16} className="text-success" /> {t("Nothing downloading — open Prism")}
          </button>
        )}
      </div>
    </WindowFrame>
  );
}

function MiniRow({ id, onOpen }: { id: string; onOpen: () => void }) {
  const formatSpeed = useSpeedFormatter();
  const item = useApp((s) => s.items[id]);
  const progress = useThrottledStore(useApp, (s) => s.progress[id], 500);
  if (!item) return null;
  const p = progressOf(item, progress);
  const sv = statusView(item, progress);
  return (
    <button type="button" className="mini__row" onClick={onOpen} data-tip={sv.detail}>
      <span className="mini__r1">
        <FileTile item={item} size={20} thumbWidth={28} />
        <span className="ellipsis">{item.fileName}</span>
        <b className="tnum">{formatPct(p.pct)}</b>
      </span>
      <ProgressBar value={p.fraction} state={sv.bar} size="thin" label={t("{name} progress", { name: item.fileName })} />
      <span className="mini__r2 tnum">
        {progress?.speed ? `${formatSpeed(progress.speed)} · ${t("{time} left", { time: formatDuration(progress.etaSecs) })}` : sv.label}
      </span>
    </button>
  );
}

/** The mini window's width at 100 %, as `spec("mini")` in windows.rs. */
const MINI_WIDTH = 360;

/** Shrink/grow the window to its content, keeping the bottom edge in place (it sits above the
 *  taskbar), and its right edge when the interface size changes its width (#86). */
function useFitHeight(rows: number) {
  // The page may be zoomed (#86): the window is taller by as much.
  const zoom = useApp((s) => windowScale(s.settings));
  useLayoutEffect(() => {
    if (!inTauri) return;
    // The frame fills the window, so measure its parts instead of the frame itself.
    const title = document.querySelector<HTMLElement>(".mini .wtitle");
    const list = document.querySelector<HTMLElement>(".mini__list");
    if (!title || !list) return;
    const listStyle = getComputedStyle(list);
    const height = Math.ceil((title.offsetHeight + list.scrollHeight + parseFloat(listStyle.marginTop) + parseFloat(listStyle.marginBottom) + 2) * zoom);
    void (async () => {
      const { getCurrentWindow, LogicalSize, PhysicalPosition } = await import("@tauri-apps/api/window");
      const win = getCurrentWindow();
      const [scale, pos, inner] = await Promise.all([win.scaleFactor(), win.outerPosition(), win.innerSize()]);
      const width = Math.round(MINI_WIDTH * zoom);
      const target = Math.round(height * scale);
      const wider = Math.round(width * scale) - inner.width;
      if (Math.abs(target - inner.height) < 2 && Math.abs(wider) < 2) return;
      await win.setSize(new LogicalSize(Math.abs(wider) < 2 ? inner.width / scale : width, height));
      await win.setPosition(new PhysicalPosition(Math.abs(wider) < 2 ? pos.x : pos.x - wider, pos.y + inner.height - target));
    })().catch(() => undefined);
  }, [rows, zoom]);
}
