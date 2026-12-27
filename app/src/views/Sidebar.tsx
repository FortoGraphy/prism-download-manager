import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { BrandTile } from "../components/LogoMark";
import { openMenuAt } from "../components/MenuHost";
import { Sparkline } from "../components/Visuals";
import { Icon, type IconName } from "../design/icons";
import { actions, patchSettings } from "../lib/actions";
import { api, type IntegrationStatus } from "../lib/api";
import { useSpeedFormatter } from "../lib/speedDisplay";
import { t, tr } from "../lib/i18n";
import { categoryIcon, displayName } from "../lib/present";
import { Ring } from "../lib/ring";
import { type AppState, counts, useApp, type View } from "../lib/store";
import { openSend, openTools, selectedFilePaths, selectedMediaPaths } from "../lib/tools";
import { attempt, useUi } from "../lib/ui";
import { openFolderLabel } from "../lib/platform";

const same = (a: View, b: View) => a.kind === b.kind && ("id" in a ? a.id : "") === ("id" in b ? b.id : "");

function NavItem({ view, icon, label, extra, onContext }: { view: View; icon: IconName; label: string; extra?: ReactNode; onContext?: (e: React.MouseEvent) => void }) {
  const current = useApp((s) => same(s.view, view));
  const rail = useUi((s) => s.sidebarCollapsed);
  return (
    <button
      type="button"
      className="side-item"
      aria-current={current ? "true" : undefined}
      aria-label={rail ? label : undefined}
      data-tip={rail ? label : undefined}
      onClick={() => useApp.getState().setView(view)}
      onContextMenu={
        onContext &&
        ((e) => {
          e.preventDefault();
          onContext(e);
        })
      }
    >
      <Icon name={icon} size={16} />
      <span className="side-item__label">{label}</span>
      {extra}
    </button>
  );
}

const Count = ({ n }: { n: number }) => <span className="count">{n}</span>;

/** A Tools entry: opens the Tools window (with the selected finished media files, if any). */
function ToolItem({ icon, label, tab }: { icon: IconName; label: string; tab: "convert" | "shrink" }) {
  const rail = useUi((s) => s.sidebarCollapsed);
  return (
    <button type="button" className="side-item" aria-label={rail ? label : undefined} data-tip={rail ? label : undefined} onClick={() => openTools({ tab, paths: selectedMediaPaths() })}>
      <Icon name={icon} size={16} />
      <span className="side-item__label">{label}</span>
    </button>
  );
}

/** The sidebar sections that can be hidden in Settings › Appearance (#224), with their icons.
 *  Categories have their own setting; queues and the grabber stay in the toolbar. */
export const SIDEBAR_SECTIONS = [
  ["queues", "Queues", "queue"],
  ["tools", "Tools", "convert"],
  ["grabber", "Grabber", "grabber"],
] as const;

/** WebView2 (Windows) and the browser preview: Chromium. WebKit (macOS, Linux) is left out: its
 *  View Transitions are new, and the toggle there stays instant. */
const CHROMIUM = typeof navigator !== "undefined" && /Chrome\//.test(navigator.userAgent);

/**
 * Collapses or expands the sidebar, with the downloads pane following its edge over a moment
 * (PR #379). The View Transitions API animates snapshots, so the glass and the long list change
 * their layout once, not every frame. Instant with reduced motion (Prism's setting, the system's
 * or lightweight mode: the root's `reduce-motion` class has them all), on WebKit, and where the
 * API is missing. The panels get their transition names only for the moment it runs.
 */
function toggleSidebar() {
  const toggle = () => {
    const ui = useUi.getState();
    ui.setSidebarCollapsed(!ui.sidebarCollapsed);
  };
  const root = document.documentElement;
  if (!CHROMIUM || !document.startViewTransition || root.classList.contains("reduce-motion")) {
    toggle();
    return;
  }
  root.classList.add("sidebar-moving");
  // Commit both panels before the webview captures the new layout.
  const transition = document.startViewTransition(() => flushSync(toggle));
  // A transition skipped (a quick second click) rejects these; the toggle happened all the same.
  transition.ready.catch(() => {});
  transition.finished.catch(() => {}).finally(() => root.classList.remove("sidebar-moving"));
}

export function Sidebar() {
  const items = useApp((s) => s.items);
  const c = useMemo(() => counts({ items } as AppState), [items]);
  const categories = useApp((s) => s.categories);
  const showCategories = useApp((s) => s.settings?.appearance.showCategories ?? true);
  // A category hidden from the sidebar can't stay the view nobody can leave by its own entry.
  useEffect(() => {
    if (!showCategories && useApp.getState().view.kind === "category") useApp.getState().setView({ kind: "all" });
  }, [showCategories]);
  const hiddenSidebar = useApp((s) => s.settings?.appearance.hiddenSidebar);
  const hidden = new Set(hiddenSidebar ?? []);
  const showQueues = !hidden.has("queues");
  const showGrabber = !hidden.has("grabber");
  // Likewise for a queue or grabber project whose section was just hidden.
  useEffect(() => {
    const kind = useApp.getState().view.kind;
    if ((!showQueues && kind === "queue") || (!showGrabber && kind === "grabber")) useApp.getState().setView({ kind: "all" });
  }, [showQueues, showGrabber]);
  const queues = useApp((s) => s.queues);
  const projects = useApp((s) => s.grabberProjects);
  const ui = useUi.getState;
  // #239: the sidebar as a narrow icon rail, kept per viewer between launches.
  const rail = useUi((s) => s.sidebarCollapsed);
  // The list scrolls without a scrollbar: a soft fade at an edge says there's more there (with
  // the Tools section, Grabber and Trash can be below the edge in a small window).
  const navRef = useRef<HTMLElement>(null);
  const [moreBelow, setMoreBelow] = useState(false);
  const [moreAbove, setMoreAbove] = useState(false);
  useEffect(() => {
    const nav = navRef.current;
    if (!nav) return;
    const check = () => {
      setMoreAbove(nav.scrollTop > 2);
      setMoreBelow(nav.scrollTop + nav.clientHeight < nav.scrollHeight - 2);
    };
    check();
    nav.addEventListener("scroll", check, { passive: true });
    const ro = new ResizeObserver(check);
    ro.observe(nav);
    for (const child of Array.from(nav.children)) ro.observe(child);
    return () => {
      nav.removeEventListener("scroll", check);
      ro.disconnect();
    };
  }, [categories.length, queues.length, projects.length]);

  const categoryMenu = (id: string) => (e: React.MouseEvent) => {
    const cat = useApp.getState().categories.find((x) => x.id === id);
    if (!cat) return;
    openMenuAt({ x: e.clientX, y: e.clientY }, [
      { label: t("Edit category…"), icon: "rename", onSelect: () => ui().openDialog({ kind: "category", category: cat }) },
      { label: openFolderLabel(), icon: "folder-open", disabled: !cat.saveDir, onSelect: () => cat.saveDir && void attempt(api.openPath(cat.saveDir)) },
      { separator: true },
      { label: t("Delete category"), icon: "delete", danger: true, disabled: cat.builtin, onSelect: () => void attempt(api.deleteCategory(cat.id), t("Could not delete the category")) },
    ]);
  };
  const queueMenu = (id: string) => (e: React.MouseEvent) => {
    const q = useApp.getState().queues.find((x) => x.id === id);
    if (!q) return;
    openMenuAt({ x: e.clientX, y: e.clientY }, [
      q.running
        ? { label: t("Stop queue"), icon: "stop-queue", onSelect: () => void attempt(api.stopQueue(q.id)) }
        : { label: t("Start queue"), icon: "start-queue", onSelect: () => void attempt(api.startQueue(q.id)) },
      { label: t("Edit schedule…"), icon: "scheduler", onSelect: () => ui().openSheet({ kind: "scheduler", queueId: q.id }) },
      { separator: true },
      { label: t("Delete queue"), icon: "delete", danger: true, disabled: q.builtin, onSelect: () => void attempt(api.deleteQueue(q.id), t("Could not delete the queue")) },
    ]);
  };

  return (
    <aside className="sidebar glass" aria-label={t("Library")} data-collapsed={rail || undefined}>
      <div className="brand" data-tauri-drag-region>
        <BrandTile size={28} />
        <span className="brand__name" data-tauri-drag-region>
          Prism
        </span>
        <button
          type="button"
          className="tb-btn"
          aria-label={rail ? t("Expand sidebar") : t("Collapse sidebar")}
          aria-expanded={!rail}
          data-tip={rail ? t("Expand sidebar") : t("Collapse sidebar")}
          onClick={toggleSidebar}
        >
          <Icon name="sidebar" size={16} />
        </button>
      </div>
      <nav className="nav" ref={navRef} data-more-below={moreBelow || undefined} data-more-above={moreAbove || undefined}>
        <NavItem view={{ kind: "all" }} icon="all" label={t("All downloads")} extra={<Count n={c.all} />} />
        <NavItem view={{ kind: "status", id: "unfinished" }} icon="unfinished" label={t("Unfinished")} extra={<Count n={c.unfinished} />} />
        <NavItem view={{ kind: "status", id: "finished" }} icon="finished" label={t("Finished")} extra={<Count n={c.finished} />} />

        {showCategories && <Section title={t("Categories")} onAdd={() => ui().openDialog({ kind: "category" })} addLabel={t("New category")} />}
        {showCategories && categories.map((cat) => (
          <NavItem
            key={cat.id}
            view={{ kind: "category", id: cat.id }}
            icon={categoryIcon(cat)}
            label={displayName(cat.name)}
            extra={<Count n={c.byCategory[cat.id] ?? 0} />}
            onContext={categoryMenu(cat.id)}
          />
        ))}

        {showQueues && <Section title={t("Queues")} onAdd={() => ui().openSheet({ kind: "scheduler", queueId: "new" })} addLabel={t("New queue")} />}
        {showQueues && queues.map((q) => (
          <NavItem
            key={q.id}
            view={{ kind: "queue", id: q.id }}
            icon={q.schedule.enabled && !q.running ? "status-scheduled" : "queue"}
            label={displayName(q.name)}
            onContext={queueMenu(q.id)}
            extra={
              q.running ? (
                <span className="q-live" data-tip={t("Running")}>
                  <span className="status-dot status-dot--live" />
                  {c.byQueue[q.id] ?? 0}
                </span>
              ) : q.schedule.enabled && q.schedule.startTime ? (
                <span className="q-time" data-tip={t("Next scheduled start")}>
                  {q.schedule.startTime}
                </span>
              ) : (
                <Count n={c.byQueue[q.id] ?? 0} />
              )
            }
          />
        ))}

        {!hidden.has("tools") && (
          <>
            <Section title={t("Tools")} />
            <button type="button" className="side-item" title={t("Send files and text to devices nearby")} aria-label={rail ? t("Prism Send") : undefined} data-tip={rail ? t("Prism Send") : undefined} onClick={() => openSend(selectedFilePaths())}>
              <Icon name="send" size={16} />
              <span className="side-item__label">{t("Prism Send")}</span>
              <span className="badge badge--accent side-beta">{t("Beta")}</span>
            </button>
            <ToolItem icon="convert" label={t("Convert")} tab="convert" />
            <ToolItem icon="shrink" label={t("Make smaller")} tab="shrink" />
            <button type="button" className="side-item" title={t("Download a model from Hugging Face")} aria-label={rail ? t("AI models") : undefined} data-tip={rail ? t("AI models") : undefined} onClick={() => void attempt(api.openWindow("model"))}>
              <Icon name="model" size={16} />
              <span className="side-item__label">{t("AI models")}</span>
            </button>
          </>
        )}

        {showGrabber && <Section title={t("Grabber")} onAdd={() => ui().openSheet({ kind: "grabber", projectId: null })} addLabel={t("New grabber project")} />}
        {showGrabber && projects.map((p) => (
          <NavItem
            key={p.id}
            view={{ kind: "grabber", id: p.id }}
            icon="grabber-project"
            label={p.name}
            extra={<Count n={p.results.files?.length ?? 0} />}
            onContext={(e) =>
              openMenuAt({ x: e.clientX, y: e.clientY }, [
                { label: t("Open project…"), icon: "grabber", onSelect: () => ui().openSheet({ kind: "grabber", projectId: p.id }) },
                { separator: true },
                { label: t("Delete project"), icon: "delete", danger: true, onSelect: () => void attempt(api.deleteGrabberProject(p.id).then(() => api.grabberProjects()).then((g) => useApp.setState({ grabberProjects: g }))) },
              ])
            }
          />
        ))}
        {/* Trash sits under the Grabber heading; without it, a line keeps it out of the section above. */}
        {!showGrabber && <div className="side-divider" role="separator" />}
        <NavItem
          view={{ kind: "trash" }}
          icon="trash"
          label={t("Trash")}
          extra={<Count n={c.trash} />}
          onContext={(e) => openMenuAt({ x: e.clientX, y: e.clientY }, [{ label: t("Empty trash"), icon: "delete", danger: true, disabled: !c.trash, onSelect: () => void attempt(api.emptyTrash(), t("Could not empty the trash")) }])}
        />
      </nav>
      <SpeedCard />
      <SideFooter />
    </aside>
  );
}

function Section({ title, onAdd, addLabel }: { title: string; onAdd?: () => void; addLabel?: string }) {
  return (
    <div className="side-section">
      <span className="t-overline">{title}</span>
      {onAdd ? (
        <button type="button" className="side-section__add" aria-label={addLabel} data-tip={addLabel} onClick={onAdd}>
          <Icon name="plus" size={14} />
        </button>
      ) : (
        <span className="side-section__add" style={{ visibility: "hidden" }} aria-hidden="true" />
      )}
    </div>
  );
}

/** Total speed with a 60-sample sparkline (1 sample/s, component-level ring buffer). */
function SpeedCard() {
  const formatSpeed = useSpeedFormatter();
  const rail = useUi((s) => s.sidebarCollapsed);
  const ring = useRef(new Ring(60));
  const [samples, setSamples] = useState<number[]>([]);
  const limiter = useApp((s) => s.settings?.downloads.speedLimiterEnabled ?? false);
  const limit = useApp((s) => s.settings?.downloads.speedLimit ?? 0);
  const [peak, setPeak] = useState(0);

  useEffect(() => {
    const sample = () => {
      const total = Object.values(useApp.getState().progress).reduce((sum, p) => sum + (p.speed || 0), 0);
      ring.current.push(total);
      setSamples(ring.current.values());
      setPeak((p) => Math.max(p, total));
    };
    sample();
    const timer = window.setInterval(sample, 1000);
    return () => window.clearInterval(timer);
  }, []);

  const now = samples[samples.length - 1] ?? 0;
  const [num, unit] = useMemo(() => {
    const s = formatSpeed(now, true);
    const i = s.indexOf(" ");
    return [s.slice(0, i), s.slice(i + 1)];
  }, [now, formatSpeed]);

  return (
    <section className="speedcard" aria-label={t("Total speed")} data-tip={rail ? t("Total speed") : undefined}>
      <div className="speedcard__top">
        <span className="t-overline">{t("Total speed")}</span>
      </div>
      <div className="speedcard__val tnum">
        {num}
        <small>{unit}</small>
      </div>
      <Sparkline samples={samples.length > 1 ? samples : [0, 0]} />
      <div className="speedcard__row">
        <button type="button" className="linklike" onClick={() => void actions.toggleLimiter()} data-tip={t("Toggle speed limiter")} data-kbd="Ctrl L">
          <Icon name="speed-limiter" size={13} /> {tr("Limit {limit}", { limit: <b>{limiter ? formatSpeed(limit) : t("Off")}</b> })}
        </button>
        <span>{tr("Peak {speed}", { speed: <b>{formatSpeed(peak)}</b> })}</span>
      </div>
    </section>
  );
}

function SideFooter() {
  const rail = useUi((s) => s.sidebarCollapsed);
  const [status, setStatus] = useState<IntegrationStatus | null>(null);
  const theme = useApp((s) => s.settings?.appearance.theme ?? "system");
  useEffect(() => {
    const load = () => void api.integrationStatus().then(setStatus, () => setStatus(null));
    load();
    const timer = window.setInterval(load, 30_000);
    return () => window.clearInterval(timer);
  }, []);
  const ok = !!status?.extensionConnected;
  // Set up before but quiet now: the browser is closed (the extension says hello on browser
  // start and every few minutes while it runs). Not a warning: it connects when the browser opens.
  const closed = !ok && !!status?.lastSeen;
  const resolved = document.documentElement.dataset.theme;
  return (
    <div className="side-foot">
      <button
        type="button"
        className="side-foot__status"
        onClick={() => useUi.getState().openSheet({ kind: "settings", section: "browser" })}
        aria-label={rail ? t("Browser integration") : undefined}
        data-tip={ok ? t("The browser extension is connected") : closed ? t("Prism connects when your browser is open") : t("Set up browser integration")}
      >
        <Icon name="browser" size={15} />
        <span className="ellipsis">
          {tr("Browser {status}", {
            status: <span className={ok ? "text-success" : closed ? "text-tertiary" : "text-warning"}>{status ? (ok ? t("connected") : closed ? t("closed") : t("not connected")) : "…"}</span>,
          })}
        </span>
      </button>
      <button
        type="button"
        className="tb-btn"
        aria-label={t("Toggle theme")}
        data-tip={theme === "dark" ? t("Theme: dark") : theme === "light" ? t("Theme: light") : t("Theme: system")}
        onClick={() => void patchSettings({ appearance: { theme: resolved === "dark" ? "light" : "dark" } })}
      >
        <Icon name={resolved === "dark" ? "moon" : "sun"} size={16} />
      </button>
      <button type="button" className="tb-btn" aria-label={t("Settings")} data-tip={t("Settings")} data-kbd="Ctrl ," onClick={() => useUi.getState().openSheet({ kind: "settings" })}>
        <Icon name="settings" size={16} />
      </button>
    </div>
  );
}
