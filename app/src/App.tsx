import { MotionConfig } from "motion/react";
import { lazy, Suspense, useEffect, useState } from "react";
import { MenuHost } from "./components/MenuHost";
import { Problem, ProblemBoundary } from "./components/Problem";
import { ToastHost } from "./components/ToastHost";
import { TooltipHost } from "./components/TooltipHost";
import { loadLanguage, setCalendar, setLanguage, t } from "./lib/i18n";
import { applyPreviewParams } from "./lib/previewParams";
import { type Route, parseRoute } from "./lib/route";
import { patchSettings } from "./lib/actions";
import { api, onAppEvent } from "./lib/api";
import { watchAsleep } from "./lib/asleep";
import { reportProblem, reportStart } from "./lib/problems";
import { useApp } from "./lib/store";
import { win } from "./lib/win";
import { stepScale } from "./lib/zoom";
import { MainWindow } from "./views/MainWindow";

// Secondary windows are separate webviews; each only loads its own chunk.
const CaptureWindow = lazy(() => import("./windows/CaptureWindow"));
const AddUrlWindow = lazy(() => import("./windows/AddUrlWindow"));
const BatchWindow = lazy(() => import("./windows/BatchWindow"));
const VideoWindow = lazy(() => import("./windows/VideoWindow"));
const TorrentWindow = lazy(() => import("./windows/TorrentWindow"));
const ModelWindow = lazy(() => import("./windows/ModelWindow"));
const ToolsWindow = lazy(() => import("./windows/ToolsWindow"));
const SendWindow = lazy(() => import("./windows/SendWindow"));
const CompleteWindow = lazy(() => import("./windows/CompleteWindow"));
const DetailsWindow = lazy(() => import("./windows/DetailsWindow"));
const MiniWindow = lazy(() => import("./windows/MiniWindow"));
const DropzoneWindow = lazy(() => import("./windows/DropzoneWindow"));

function View({ route }: { route: Route }) {
  switch (route.name) {
    case "main":
      return <MainWindow />;
    case "capture":
      return <CaptureWindow id={route.id} />;
    case "addurl":
      return <AddUrlWindow />;
    case "batch":
      return <BatchWindow id={route.id} />;
    case "video":
      return <VideoWindow id={route.id} />;
    case "torrent":
      return <TorrentWindow source={route.source} />;
    case "torrentfiles":
      return <TorrentWindow itemId={route.id} />;
    case "model":
      return <ModelWindow source={route.source} />;
    case "tools":
      return <ToolsWindow request={route.request} />;
    case "send":
      return <SendWindow route={{ paths: route.paths }} />;
    case "complete":
      return <CompleteWindow id={route.id} />;
    case "details":
      return <DetailsWindow id={route.id} />;
    case "progress":
      return <DetailsWindow id={route.id} simple />;
    case "mini":
      return <MiniWindow />;
    case "dropzone":
      return <DropzoneWindow />;
  }
}

/** Cmd+W on a Mac (#453): closes what is on top in this window (a menu, a dialog, Settings), as
 *  Escape does, and the window itself when there is nothing over it. */
function useCloseShortcut() {
  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void onAppEvent<string>("close-shortcut", async (label) => {
      if (label !== (await win.label())) return;
      const over = [...document.querySelectorAll<HTMLElement>(".modal-scrim, .menu--floating")].pop();
      if (!over) return void win.close();
      const target = over.contains(document.activeElement) ? document.activeElement! : (over.querySelector('[role="dialog"]') ?? over);
      target.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true }));
    }).then((f) => (gone ? f() : (off = f)));
    return () => {
      gone = true;
      off?.();
    };
  }, []);
}

/** Ctrl+plus, Ctrl+minus and Ctrl+0 change the interface size (#86) from any window, as they
 *  zoom a page in a browser. The keys' place counts too: on a Czech keyboard Ctrl+0 types "é". */
function useZoomKeys() {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
      const dir =
        e.key === "+" || e.key === "=" || e.code === "NumpadAdd"
          ? 1
          : e.key === "-" || e.code === "NumpadSubtract"
            ? -1
            : e.key === "0" || e.code === "Digit0" || e.code === "Numpad0"
              ? 0
              : null;
      const settings = useApp.getState().settings;
      if (dir === null || !settings) return;
      e.preventDefault();
      const now = settings.appearance.uiScale ?? 100;
      const next = stepScale(now, dir);
      if (next !== now) void patchSettings({ appearance: { uiScale: next } });
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** How long a window may stay empty while Prism answers, before it says that it's still starting. */
const SLOW_START = 8000;

export function App() {
  const [route, setRoute] = useState(() => parseRoute(location.hash));
  const ready = useApp((s) => s.ready);
  // Lightweight mode (#396) reduces motion too.
  const reduced = useApp((s) => (s.settings?.appearance.lightweight ? "reduced" : s.settings?.appearance.motion));
  // Set before the views render; changing the language or calendar remounts them in the new one.
  const chosen = useApp((s) => s.settings?.general.language);
  // The language shown: the chosen one once its texts are loaded, until then the one before.
  const [shown, setShown] = useState<{ language: string | undefined } | null>(null);
  const [trouble, setTrouble] = useState<"slow" | { error: unknown } | null>(null);
  useEffect(() => {
    if (!ready) return;
    let current = true;
    const show = () => current && setShown({ language: chosen });
    // Texts that can't be loaded show in English.
    loadLanguage(chosen).then(show, show);
    return () => {
      current = false;
    };
  }, [ready, chosen]);
  const lang = setLanguage(shown?.language);
  const cal = setCalendar(useApp((s) => s.settings?.general.calendar));
  useZoomKeys();
  useCloseShortcut();

  useEffect(() => {
    const on = () => setRoute(parseRoute(location.hash));
    window.addEventListener("hashchange", on);
    watchAsleep();
    useApp
      .getState()
      .init()
      .then(applyPreviewParams, (error: unknown) => {
        reportProblem("Prism did not answer", error);
        setTrouble({ error });
      });
    return () => window.removeEventListener("hashchange", on);
  }, []);

  // Neither started nor failed: say so instead of an empty window (#566).
  const starting = !(ready && shown);
  useEffect(() => {
    if (!starting) {
      setTrouble(null);
      if (parseRoute(location.hash).name === "main") reportStart();
      return;
    }
    const timer = window.setTimeout(() => {
      reportProblem(`still starting after ${SLOW_START / 1000} s (${ready ? "texts" : "no answer from Prism"})`);
      setTrouble((now) => now ?? "slow");
    }, SLOW_START);
    return () => window.clearTimeout(timer);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [starting]);

  useEffect(() => {
    document.documentElement.dataset.window = route.name;
  }, [route.name]);

  // The tray menu and notifications follow the language the main window uses.
  useEffect(() => {
    if (shown && route.name === "main") void api.setUiLanguage(lang).catch(() => {});
  }, [shown, route.name, lang]);

  return (
    <MotionConfig reducedMotion={reduced === "reduced" ? "always" : reduced === "full" ? "never" : "user"}>
      {ready && shown ? (
        <ProblemBoundary>
          <Suspense fallback={null}>
            <View key={`${lang}-${cal}`} route={route} />
          </Suspense>
        </ProblemBoundary>
      ) : trouble === "slow" ? (
        <Problem title={t("Prism is still starting…")} text={t("This takes longer than usual.")} />
      ) : (
        trouble && <Problem title={t("Prism could not start")} text={t("Prism couldn't show this window. Your downloads keep running.")} error={trouble.error} />
      )}
      <ProblemBoundary quiet>
        <TooltipHost />
        <MenuHost />
        <ToastHost />
      </ProblemBoundary>
    </MotionConfig>
  );
}
