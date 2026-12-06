import { MotionConfig } from "motion/react";
import { lazy, Suspense, useEffect, useState } from "react";
import { MenuHost } from "./components/MenuHost";
import { ToastHost } from "./components/ToastHost";
import { TooltipHost } from "./components/TooltipHost";
import { setLanguage, t } from "./lib/i18n";
import { applyPreviewParams } from "./lib/previewParams";
import { type Route, parseRoute } from "./lib/route";
import { patchSettings } from "./lib/actions";
import { api } from "./lib/api";
import { useApp } from "./lib/store";
import { authState, inServer, openWindowsForEvents, serverVersion } from "./lib/server";
import { attempt } from "./lib/ui";
import { stepScale } from "./lib/zoom";
import { AuthScreen } from "./views/AuthScreen";
import { MainWindow } from "./views/MainWindow";

// Secondary windows are separate webviews; each only loads its own chunk.
const CaptureWindow = lazy(() => import("./windows/CaptureWindow"));
const AddUrlWindow = lazy(() => import("./windows/AddUrlWindow"));
const BatchWindow = lazy(() => import("./windows/BatchWindow"));
const VideoWindow = lazy(() => import("./windows/VideoWindow"));
const TorrentWindow = lazy(() => import("./windows/TorrentWindow"));
const ModelWindow = lazy(() => import("./windows/ModelWindow"));
const ToolsWindow = lazy(() => import("./windows/ToolsWindow"));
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
    case "model":
      return <ModelWindow source={route.source} />;
    case "tools":
      return <ToolsWindow request={route.request} />;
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

/** Ctrl+plus, Ctrl+minus and Ctrl+0 change the interface size (#86) from any window, as they
 *  zoom a page in a browser. The keys' place counts too: on a Czech keyboard Ctrl+0 types "é". */
function useZoomKeys() {
  useEffect(() => {
    // In a browser (Prism on a server) the browser's own zoom does it.
    if (inServer) return;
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

/** On a server, a page of its own (not a dialog frame) first makes sure someone is signed in. */
type Gate = "checking" | "open" | { setup: boolean };

export function App() {
  const [route, setRoute] = useState(() => parseRoute(location.hash));
  const [gate, setGate] = useState<Gate>(() => (inServer && window.top === window ? "checking" : "open"));
  const ready = useApp((s) => s.ready);
  const reduced = useApp((s) => s.settings?.appearance.motion);
  // Set before the views render; changing the language remounts them in the new one.
  const lang = setLanguage(useApp((s) => s.settings?.general.language));
  useZoomKeys();

  useEffect(() => {
    const on = () => setRoute(parseRoute(location.hash));
    window.addEventListener("hashchange", on);
    return () => window.removeEventListener("hashchange", on);
  }, []);

  useEffect(() => {
    if (gate !== "checking") return;
    void authState().then(
      (s) => setGate(s.signedIn ? "open" : { setup: !s.account }),
      () => setGate({ setup: false }),
    );
  }, [gate]);

  useEffect(() => {
    if (gate === "open") void attempt(useApp.getState().init(), t("Prism could not start")).then(applyPreviewParams);
  }, [gate]);

  useEffect(() => {
    if (gate === "open") document.documentElement.dataset.window = route.name;
  }, [route.name, gate]);

  // On a server the main page opens the windows the desktop app's shell opens (Download File,
  // video, Download complete…), as frames over itself.
  useEffect(() => {
    if (!inServer || !ready || route.name !== "main" || window.top !== window) return;
    return openWindowsForEvents(() => useApp.getState().settings);
  }, [ready, route.name]);

  // The tray menu and notifications follow the language the main window uses.
  useEffect(() => {
    if (ready && route.name === "main") void api.setUiLanguage(lang).catch(() => {});
  }, [ready, route.name, lang]);

  if (typeof gate === "object") {
    return (
      <>
        <AuthScreen setup={gate.setup} version={serverVersion()} onDone={() => void authState().finally(() => setGate("open"))} />
        <ToastHost />
      </>
    );
  }

  return (
    <MotionConfig reducedMotion={reduced === "reduced" ? "always" : reduced === "full" ? "never" : "user"}>
      {ready && (
        <Suspense fallback={null}>
          <View key={lang} route={route} />
        </Suspense>
      )}
      <TooltipHost />
      <MenuHost />
      <ToastHost />
    </MotionConfig>
  );
}
