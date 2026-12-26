import { useEffect, useMemo, useState } from "react";
import { Icon } from "../design/icons";
import { openMenuAt } from "../components/MenuHost";
import { patchSettings } from "../lib/actions";
import { api } from "../lib/api";
import { formatBytes, formatSpeed } from "../lib/format";
import { t, tr } from "../lib/i18n";
import { displayName } from "../lib/present";
import { activeProfileOf, applyProfilePatch, profilesByMode } from "../lib/proxyProfiles";
import { isActive, useApp } from "../lib/store";
import type { PostAction } from "../lib/types";
import { attempt, type MenuEntry, useUi } from "../lib/ui";
import { WHEN_DONE } from "../lib/whenDone";

/** Glass status bar overlaying the bottom of the list. */
export function StatusBar() {
  const speed = useApp((s) => Object.values(s.progress).reduce((sum, p) => sum + (p.speed || 0), 0));
  const items = useApp((s) => s.items);
  const queues = useApp((s) => s.queues);
  const limiter = useApp((s) => s.settings?.downloads.speedLimiterEnabled ?? false);
  const limit = useApp((s) => s.settings?.downloads.speedLimit ?? 0);
  const proxy = useApp((s) => s.settings?.proxy);
  const dir = useApp((s) => s.settings?.downloads.defaultDir ?? "");
  const whenDone = useApp((s) => WHEN_DONE.find((a) => a.type === s.whenDone && a.type !== "none"));
  const bottomOpen = useUi((s) => s.bottomOpen);
  // The sidebar shows the total speed and the browser's state; only the compact view, which has
  // no sidebar, shows them here (two readouts of the same thing disagreed now and then).
  const compact = useApp((s) => s.settings?.appearance.compactView ?? false);
  const [free, setFree] = useState<number | null>(null);
  const [next, setNext] = useState<[string, string | null][]>([]);
  const [integrationOk, setIntegrationOk] = useState<boolean | null>(null);

  const c = useMemo(() => {
    let active = 0;
    let queued = 0;
    let left = 0;
    for (const i of Object.values(items)) {
      if (i.trashed) continue;
      if (i.status !== "completed" && i.size) left += Math.max(0, i.size - (i.downloaded || 0));
      if (isActive(i.status)) active++;
      else if (i.status === "queued") queued++;
    }
    return { active, queued, left };
  }, [items]);
  const selection = useApp((s) => s.selection);
  // Sizes that aren't known yet don't count.
  const picked = useMemo(() => selection.reduce((sum, id) => sum + (items[id]?.size || 0), 0), [selection, items]);

  useEffect(() => {
    if (!dir) return;
    const load = () => {
      void api.freeSpace(dir).then(setFree, () => setFree(null));
      void api.nextScheduleRuns().then(setNext, () => setNext([]));
      if (compact) void api.integrationStatus().then((s) => setIntegrationOk(!!s.extensionConnected || s.browsers.some((b) => b.registered)), () => setIntegrationOk(null));
    };
    load();
    const timer = window.setInterval(load, 60_000);
    return () => window.clearInterval(timer);
  }, [dir, queues, compact]);

  const running = queues.filter((q) => q.running);
  const upcoming = next.find(([, at]) => at);
  const upcomingQueue = upcoming && queues.find((q) => q.id === upcoming[0]);

  return (
    <footer className="statusbar glass blur-md edge-top">
      {compact && (
        <span className="sb down" data-tip={t("Total download speed")}>
          <Icon name="arrow-down" size={12} strokeWidth={2.2} />
          <b>{speed ? formatSpeed(speed) : "0 B/s"}</b>
        </span>
      )}
      <button type="button" className="sb sb--btn" onClick={(e) => openDownloadsMenu(e.currentTarget)} data-tip={t("Downloads at once")} aria-haspopup="menu">
        {/* One flex item, so the gap between a button's icon and text doesn't split the words. */}
        <span>{tr("{active} active · {queued} queued", { active: <b>{c.active}</b>, queued: <b>{c.queued}</b> })}</span>
      </button>
      {whenDone && (
        <button type="button" className="sb sb--btn is-on" onClick={(e) => openDownloadsMenu(e.currentTarget)} data-tip={t("When everything finishes")} aria-haspopup="menu">
          <Icon name={whenDone.icon} size={12} strokeWidth={2} />
          {t(whenDone.label)}
        </button>
      )}
      {c.left > 0 && selection.length < 2 && (
        <span className="sb sb--left" data-tip={t("Still to download, of all unfinished downloads with a known size")}>
          {tr("{size} to go", { size: <b>{formatBytes(c.left)}</b> })}
        </span>
      )}
      {selection.length > 1 && (
        <span className="sb">{tr("{n} selected · {size}", { n: <b>{selection.length}</b>, size: <b>{picked ? formatBytes(picked) : "—"}</b> })}</span>
      )}
      {running.length > 0 && (
        <span className="sb">
          <Icon name="queue" size={12} strokeWidth={2} />
          {t("{queues} running", { queues: running.map((q) => displayName(q.name)).join(", ") })}
        </span>
      )}
      {upcoming && upcomingQueue && (
        <span className="sb" data-tip={t("Next scheduled start")}>
          <Icon name="status-scheduled" size={12} strokeWidth={2} />
          {tr("{queue} at {time}", { queue: displayName(upcomingQueue.name), time: <b>{upcoming[1]?.slice(-5)}</b> })}
        </span>
      )}
      <span className="spacer" />
      {/* Quick proxy switch (#222), once a proxy or saved profile has been set up in Settings › Proxy. */}
      {proxy && (proxy.address.trim() || proxy.mode === "none" || (proxy.profiles?.length ?? 0) > 0) && (
        <button type="button" className={`sb sb--btn${proxy.mode === "http" || proxy.mode === "socks5" ? " is-on" : ""}`} onClick={(e) => openProxyMenu(e.currentTarget)} data-tip={t("Proxy")}>
          <Icon name="proxy" size={12} strokeWidth={2} />
          {tr("Proxy {value}", { value: <b>{activeProfileOf(proxy)?.name.trim() || proxyLabel(proxy.mode)}</b> })}
        </button>
      )}
      <button type="button" className={`sb sb--btn${limiter ? " is-on" : ""}`} onClick={(e) => openLimitMenu(e.currentTarget)} data-tip={t("Speed limit")} data-kbd="Ctrl L">
        <Icon name="speed-limiter" size={12} strokeWidth={2} />
        {tr("Limit {value}", { value: <b>{limiter ? `${formatBytes(limit)}/s` : t("Off")}</b> })}
      </button>
      {free != null && (
        <span className="sb" data-tip={dir}>
          <Icon name="hard-drive" size={12} strokeWidth={2} />
          {tr("{size} free", { size: <b>{formatBytes(free)}</b> })}
        </span>
      )}
      {compact && (
        <button type="button" className={`sb sb--btn ${integrationOk ? "ok" : "warn"}`} onClick={() => useUi.getState().openSheet({ kind: "settings", section: "browser" })}>
          <Icon name={integrationOk ? "shield" : "warning"} size={12} strokeWidth={2} />
          {integrationOk ? t("Integration OK") : t("Integration !")}
        </button>
      )}
      <button
        type="button"
        className="sb sb--btn"
        aria-label={bottomOpen ? t("Hide details pane") : t("Show details pane")}
        data-tip={bottomOpen ? t("Hide details pane") : t("Show details pane")}
        onClick={() => useUi.getState().setBottom({ bottomOpen: !bottomOpen })}
      >
        <Icon name={bottomOpen ? "chevron-down" : "chevron-up"} size={13} strokeWidth={2} />
      </button>
    </footer>
  );
}

/** The menu of the download counts: how many run at once (#359, #492), and what happens once,
 * when everything that runs and waits now is done. */
function openDownloadsMenu(el: HTMLElement) {
  const { settings, whenDone } = useApp.getState();
  if (!settings) return;
  const max = settings.downloads.maxSimultaneous;
  const counts = [...new Set([1, 2, 3, 5, 10, max].filter((v) => v > 0))].sort((a, b) => a - b);
  const setWhenDone = (type: PostAction["type"]) =>
    void attempt(api.setWhenDone({ type } as PostAction).then(() => useApp.setState({ whenDone: type })), t("Could not save settings"));
  openMenuAt(el, [
    { heading: t("Downloads at once") },
    ...[0, ...counts].map((v) => ({
      label: v ? String(v) : t("No limit"),
      checked: max === v,
      onSelect: () => void patchSettings({ downloads: { maxSimultaneous: v } }),
    })),
    { separator: true },
    { heading: t("When everything finishes") },
    ...WHEN_DONE.map((a) => ({ label: t(a.label), checked: whenDone === a.type, onSelect: () => setWhenDone(a.type) })),
  ]);
}

const DEFAULT_PRESETS = [10 << 20, 2 << 20, 256 << 10];

/** The Limit button's menu: no limit, or one of the quick limits set in Settings › Speed & queues
 * (the slowest is a "snail mode" that keeps downloads going without taking the line). */
function openLimitMenu(el: HTMLElement) {
  const d = useApp.getState().settings?.downloads;
  if (!d) return;
  const presets = d.speedPresets?.filter((v) => v > 0).length ? d.speedPresets.filter((v) => v > 0) : DEFAULT_PRESETS;
  // The limit set in Settings stays on the list when it isn't one of them.
  const limits = [...new Set([...presets, d.speedLimit].filter((v) => v > 0))].sort((a, b) => b - a);
  const pick = (limit: number | null) =>
    void patchSettings({ downloads: limit == null ? { speedLimiterEnabled: false } : { speedLimit: limit, speedLimiterEnabled: true } });
  openMenuAt(el, [
    { label: t("No limit"), checked: !d.speedLimiterEnabled, onSelect: () => pick(null) },
    ...limits.map((v) => ({ label: `${formatBytes(v)}/s`, checked: d.speedLimiterEnabled && d.speedLimit === v, onSelect: () => pick(v) })),
    { separator: true },
    { label: t("Speed limit settings…"), icon: "options", onSelect: () => useUi.getState().openSheet({ kind: "settings", section: "speed" }) },
  ]);
}

type ProxyMode = "none" | "system" | "http" | "socks5";
const proxyLabel = (mode: ProxyMode) => ({ none: t("None"), system: t("System"), http: "HTTP(S)", socks5: "SOCKS5" })[mode];

/** The Proxy button's menu (#222): no proxy, the system's, or saved HTTP(S)/SOCKS5 profiles in submenus. */
function openProxyMenu(el: HTMLElement) {
  const p = useApp.getState().settings?.proxy;
  if (!p) return;
  const address = p.address.trim();
  const active = activeProfileOf(p);
  const protocolItems: MenuEntry[] = (["http", "socks5"] as const).flatMap((m): MenuEntry[] => {
    const list = profilesByMode(p, m);
    if (list.length > 0) {
      return [
        {
          label: proxyLabel(m),
          checked: p.mode === m,
          submenu: list.map((prof) => {
            const name = prof.name.trim() || t("Untitled profile");
            const addr = prof.address.trim();
            return {
              label: addr ? `${name} · ${addr}` : name,
              checked: p.mode === m && p.activeProfile === prof.id,
              onSelect: () => void patchSettings({ proxy: applyProfilePatch(prof) }),
            };
          }),
        },
      ];
    }
    if (address) {
      return [
        {
          label: `${proxyLabel(m)} · ${address}`,
          checked: p.mode === m && !active,
          onSelect: () => void patchSettings({ proxy: { mode: m, activeProfile: "" } }),
        },
      ];
    }
    return [];
  });
  openMenuAt(el, [
    { label: proxyLabel("none"), checked: p.mode === "none", onSelect: () => void patchSettings({ proxy: { mode: "none" } }) },
    { label: proxyLabel("system"), checked: p.mode === "system", onSelect: () => void patchSettings({ proxy: { mode: "system" } }) },
    ...protocolItems,
    { separator: true },
    { label: t("Proxy settings…"), icon: "options", onSelect: () => useUi.getState().openSheet({ kind: "settings", section: "proxy" }) },
  ]);
}
