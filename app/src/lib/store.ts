// Application state (zustand). Items and live progress are kept in separate maps so
// the 4 Hz progress stream only re-renders the rows that changed.

import { create } from "zustand";
import { api, onCoreEvent } from "./api";
import { isAsleep, onAsleepChange } from "./asleep";
import { parseHex, setCustomAccent } from "./color";
import { IS_WINDOWS } from "./platform";
import { parseRoute } from "./route";
import { customSoundFile, NATIVE_SOUNDS, soundFile } from "./sounds";
import { applyZoom, uiZoom } from "./zoom";
import type {
  Bootstrap,
  Category,
  CoreEvent,
  DownloadItem,
  GrabberProject,
  PostAction,
  Progress,
  Queue,
  Settings,
  Status,
} from "./types";

/** Sidebar selection: a category, a status group, a queue, a grabber project or trash. */
export type View =
  | { kind: "all" }
  | { kind: "category"; id: string }
  | { kind: "status"; id: "unfinished" | "finished" | "active" | "failed" }
  | { kind: "queue"; id: string }
  | { kind: "grabber"; id: string }
  | { kind: "trash" };

export type SortKey = "name" | "size" | "status" | "progress" | "speed" | "eta" | "added" | "lastTry" | "category" | "dir";

export interface AppState {
  ready: boolean;
  version: string;
  dataDir: string;
  items: Record<string, DownloadItem>;
  progress: Record<string, Progress>;
  categories: Category[];
  queues: Queue[];
  settings: Settings | null;
  grabberProjects: GrabberProject[];
  view: View;
  selection: string[];
  anchor: string | null;
  search: string;
  sort: { key: SortKey; dir: 1 | -1 };
  postAction: { action: string; deadline: number } | null;
  /** What happens once every download is done (#467), for this run of Prism. */
  whenDone: PostAction["type"];
  /** Finished downloads whose file is gone from its folder (#225), checked by `refreshMissing`. */
  missing: Record<string, true>;

  init: () => Promise<void>;
  refreshMissing: () => Promise<void>;
  setView: (v: View) => void;
  select: (ids: string[], anchor?: string | null) => void;
  setSearch: (s: string) => void;
  setSort: (key: SortKey) => void;
  applySettings: (s: Settings) => void;
}

const ACTIVE: Status[] = ["connecting", "downloading", "retrying", "processing"];

export const isActive = (s: Status) => ACTIVE.includes(s);

/** Categories shown in the UI (#216): off hides them in the sidebar, the download windows, the
 * details and under file names. Downloads still get one, for their folder. */
export const useCategoriesShown = (): boolean => useApp((s) => s.settings?.appearance.showCategories ?? true);

export const useApp = create<AppState>((set, get) => ({
  ready: false,
  version: "",
  dataDir: "",
  items: {},
  progress: {},
  categories: [],
  queues: [],
  settings: null,
  grabberProjects: [],
  view: { kind: "all" },
  selection: [],
  anchor: null,
  search: "",
  sort: { key: "added", dir: -1 },
  postAction: null,
  whenDone: "none",
  missing: {},

  refreshMissing: async () => {
    const ids = await api.missingFiles().catch(() => null);
    if (!ids) return;
    const before = get().missing;
    const same = ids.length === Object.keys(before).length && ids.every((id) => before[id]);
    if (!same) set({ missing: Object.fromEntries(ids.map((id) => [id, true as const])) });
  },

  init: async () => {
    if (get().ready) return;
    const [boot, native]: [Bootstrap, boolean] = await Promise.all([api.bootstrap(), api.nativeMaterial().catch(() => true)]);
    nativeMaterial = native;
    const items: Record<string, DownloadItem> = {};
    for (const i of boot.items) items[i.id] = i;
    set({
      ready: true,
      version: boot.version,
      dataDir: boot.dataDir,
      items,
      categories: boot.categories,
      queues: boot.queues,
      settings: boot.settings,
      grabberProjects: boot.grabberProjects,
      // The list it opens on (#213); the compact view has no sidebar to leave it.
      ...(boot.settings.appearance.startView === "unfinished" && !boot.settings.appearance.compactView
        ? { view: { kind: "status" as const, id: "unfinished" as const } }
        : {}),
    });
    applyAppearance(boot.settings);
    await onCoreEvent(handleEvent);
    void api.whenDone().then((a) => set({ whenDone: a?.type ?? "none" }), () => {});
  },

  setView: (view) => set({ view, selection: [], anchor: null }),
  select: (ids, anchor) => set({ selection: ids, anchor: anchor === undefined ? get().anchor : anchor }),
  setSearch: (search) => set({ search }),
  setSort: (key) => {
    const cur = get().sort;
    set({ sort: { key, dir: cur.key === key ? (cur.dir === 1 ? -1 : 1) : key === "name" ? 1 : -1 } });
  },
  applySettings: (settings) => {
    set({ settings });
    applyAppearance(settings);
  },
}));

/** Progress that came while the window was asleep: the latest of each download. */
const sleepingProgress = new Map<string, Progress>();

function applyProgress(payload: Progress[]) {
  // #41: progress that arrives after its download finished would keep the row "downloading"
  // until the window is opened again. A download that starts again always reports an active
  // status (itemUpdated) before its first progress, so a stopped item's progress is stale.
  const st = useApp.getState();
  const progress = { ...st.progress };
  for (const p of payload) {
    const item = st.items[p.id];
    if (!item || isActive(item.status)) progress[p.id] = p;
  }
  useApp.setState({ progress });
}

onAsleepChange(() => {
  if (isAsleep() || !sleepingProgress.size) return;
  const payload = [...sleepingProgress.values()];
  sleepingProgress.clear();
  applyProgress(payload);
});

export function handleEvent(e: CoreEvent) {
  const st = useApp.getState();
  switch (e.type) {
    case "itemsAdded": {
      // Also the whole list again after the window missed events (see main.rs): live progress
      // of a download that has stopped meanwhile goes.
      const items = { ...st.items };
      const progress = { ...st.progress };
      for (const i of e.payload) {
        items[i.id] = i;
        if (!isActive(i.status)) delete progress[i.id];
      }
      useApp.setState({ items, progress });
      break;
    }
    case "itemUpdated": {
      const prev = st.items[e.payload.id];
      const items = { ...st.items, [e.payload.id]: e.payload };
      // Drop stale live progress once a job stops.
      if (!isActive(e.payload.status) && st.progress[e.payload.id]) {
        const progress = { ...st.progress };
        delete progress[e.payload.id];
        useApp.setState({ items, progress });
      } else if (prev !== e.payload) {
        useApp.setState({ items });
      }
      break;
    }
    case "itemsRemoved": {
      const items = { ...st.items };
      const progress = { ...st.progress };
      for (const id of e.payload) {
        delete items[id];
        delete progress[id];
      }
      useApp.setState({ items, progress, selection: st.selection.filter((s) => !e.payload.includes(s)) });
      break;
    }
    case "progress": {
      // A minimized or hidden window keeps only the latest and shows it when it's back (#396):
      // nobody sees its rows change four times a second.
      if (isAsleep()) {
        for (const p of e.payload) sleepingProgress.set(p.id, p);
        break;
      }
      applyProgress(e.payload);
      break;
    }
    case "queuesChanged":
      useApp.setState({ queues: e.payload });
      break;
    case "categoriesChanged":
      useApp.setState({ categories: e.payload });
      break;
    case "settingsChanged":
      st.applySettings(e.payload);
      break;
    case "playSound":
      // The main window plays it, once: every open window did, at the same moment. Without a
      // main window (Prism in the tray), and on Linux always, the app does (sound.rs).
      if (!NATIVE_SOUNDS && parseRoute(location.hash).name === "main") playSound(e.payload.kind);
      break;
    case "postActionPending":
      useApp.setState({
        postAction: { action: e.payload.action.type, deadline: Date.now() + e.payload.seconds * 1000 },
      });
      break;
    case "whenDoneChanged":
      useApp.setState({ whenDone: e.payload.type });
      break;
    case "grabber":
      if (e.payload.event.type === "finished") {
        api.grabberProjects().then((grabberProjects) => useApp.setState({ grabberProjects }));
      }
      break;
    default:
      break;
  }
}

/** Reflect appearance settings on <html> (theme, accent, density, glass, motion). */
/**
 * Whether the OS puts a material behind the window (Mica on Windows 11, vibrancy on macOS).
 * Without one (Linux, Windows 10) the window keeps its own background: a see-through canvas would
 * show the desktop, whatever it looks like, behind the light or dark theme.
 */
let nativeMaterial = true;
/** This window's frame has been set (see `applyAppearance`). */
let frameSet = false;

export function applyAppearance(s: Settings) {
  const root = document.documentElement;
  const a = s.appearance;
  const systemDark = window.matchMedia?.("(prefers-color-scheme: dark)").matches ?? true;
  const theme = a.theme === "system" ? (systemDark ? "dark" : "light") : a.theme;
  root.dataset.theme = theme;
  // A custom accent sets the same tokens a preset does, on the root itself.
  const custom = a.accent === "custom" ? parseHex(a.customAccent) : null;
  root.dataset.accent = custom ? "custom" : a.accent || "prism";
  setCustomAccent(root, custom, theme === "light" ? "light" : "dark");
  root.dataset.density = a.density;
  // A font from the settings goes first; Prism's own ones fill in what it lacks (#475).
  const font = (a.uiFont ?? "").replace(/["\\;{}\n]/g, "").trim();
  if (font) root.style.setProperty("--font-sans", `"${font}", var(--font-prism)`);
  else root.style.removeProperty("--font-sans");
  // Lightweight mode (#396): no glass, material, shadows or animations, whatever the settings
  // under it say (they keep their values for when it's off again).
  const light = !!a.lightweight;
  root.classList.toggle("lightweight", light);
  root.classList.toggle("no-blur", a.reduceTransparency || light);
  root.classList.toggle("reduce-motion", motionReduced(a));
  root.classList.toggle("window-material", a.windowMaterial && nativeMaterial && !light);
  // Windows 10 (the Windows without a material) draws a square outline around every window: rounded
  // corners inside it left a gap in each corner (#505).
  root.classList.toggle("square-corners", IS_WINDOWS && !nativeMaterial);
  // A dialog keeps the frame it was created with (only the main window's changes while it's
  // open): with the class following the setting, one open at the switch lost its buttons.
  if (!frameSet || parseRoute(location.hash).name === "main") {
    root.classList.toggle("system-frame", !!a.systemTitleBar);
    frameSet = true;
  }
  applyZoom(uiZoom(s));
}

/** Motion is reduced: by the setting, by the system's when Prism follows it, or by lightweight mode. */
export function motionReduced(a: Settings["appearance"]): boolean {
  if (a.lightweight || a.motion === "reduced") return true;
  return a.motion === "system" && typeof window !== "undefined" && !!window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
}

if (typeof window !== "undefined") {
  window.matchMedia?.("(prefers-color-scheme: dark)").addEventListener?.("change", () => {
    const s = useApp.getState().settings;
    if (s) applyAppearance(s);
  });
}

const soundCache: Record<string, HTMLAudioElement> = {};
/** A sound of one's own plays this long at most (#190), as CUSTOM_MAX in sound.rs. */
export const CUSTOM_SOUND_MAX_MS = 5000;
/** The sound playing now: a new one stops it, so sounds picked one after another don't overlap
 *  (#190). */
let playing: { audio: HTMLAudioElement; timer?: ReturnType<typeof setTimeout> } | null = null;

function start(audio: HTMLAudioElement, volume: number, maxMs?: number) {
  if (playing) {
    clearTimeout(playing.timer);
    if (playing.audio !== audio) playing.audio.pause();
  }
  audio.volume = volume;
  audio.currentTime = 0;
  const now = { audio, timer: maxMs ? setTimeout(() => audio.pause(), maxMs) : undefined };
  playing = now;
  return audio.play();
}
/** Sound files of the user's own, read once each (by path; the address of their bytes). */
const customCache: Record<string, Promise<string>> = {};

/** Plays `kind`'s sound; `completeSound` previews a complete sound other than the chosen one. */
export function playSound(kind: string, completeSound?: string) {
  const s = useApp.getState().settings;
  if (!s?.sounds.enabled) return;
  if (NATIVE_SOUNDS) {
    void api.playSound(kind, completeSound).catch(() => undefined);
    return;
  }
  const complete = completeSound ?? s.sounds.completeSound;
  const volume = Math.max(0, Math.min(1, s.sounds.volume));
  const builtIn = () => {
    const file = soundFile(kind, complete);
    const audio = (soundCache[file] ??= new Audio(`/sounds/${file}.wav`));
    void start(audio, volume).catch(() => undefined);
  };
  const custom = customSoundFile(s.sounds, kind, complete);
  if (!custom) return builtIn();
  // A file of one's own (#67): read through the app (the window can't open local files), and
  // Prism's sound when it can't be read or played.
  const src = (customCache[custom] ??= api.readSoundFile(custom).then((b) => URL.createObjectURL(new Blob([b]))));
  src.then(
    (url) => {
      const audio = (soundCache[`custom:${custom}`] ??= new Audio(url));
      return start(audio, volume, CUSTOM_SOUND_MAX_MS);
    },
  ).catch(() => {
    delete customCache[custom];
    delete soundCache[`custom:${custom}`];
    builtIn();
  });
}

const compareNames = new Intl.Collator(undefined, { numeric: true, sensitivity: "accent" }).compare;

/** Items visible in the current view, filtered by search and sorted. */
export function visibleItems(st: AppState): DownloadItem[] {
  const { view, search, sort } = st;
  const q = search.trim().toLowerCase();
  const all = Object.values(st.items);
  const filtered = all.filter((i) => {
    if (view.kind === "trash") {
      if (!i.trashed) return false;
    } else if (i.trashed) return false;
    switch (view.kind) {
      case "category":
        if (i.category !== view.id) return false;
        break;
      case "status":
        if (view.id === "finished" && i.status !== "completed") return false;
        if (view.id === "unfinished" && i.status === "completed") return false;
        if (view.id === "active" && !isActive(i.status) && i.status !== "queued") return false;
        if (view.id === "failed" && i.status !== "failed") return false;
        break;
      case "queue":
        if (i.queueId !== view.id) return false;
        break;
      case "grabber":
        if (i.grabberProject !== view.id) return false;
        break;
    }
    if (q && !i.fileName.toLowerCase().includes(q) && !i.url.toLowerCase().includes(q) && !i.description.toLowerCase().includes(q))
      return false;
    return true;
  });
  const prog = st.progress;
  const val = (i: DownloadItem): number | string => {
    switch (sort.key) {
      case "size":
        return i.size ?? -1;
      case "status":
        return i.status;
      case "progress":
        return prog[i.id]?.fraction ?? (i.size ? (prog[i.id]?.downloaded ?? i.downloaded) / i.size : i.status === "completed" ? 1 : 0);
      case "speed":
        return prog[i.id]?.speed ?? 0;
      case "eta":
        return prog[i.id]?.etaSecs ?? Number.MAX_SAFE_INTEGER;
      case "lastTry":
        return i.lastTryAt ?? 0;
      case "category":
        return i.category;
      case "dir":
        return i.saveDir.toLowerCase();
      case "added":
      default:
        return i.addedAt;
    }
  };
  // Inside a queue the user-defined order wins unless another column is chosen.
  const byQueue = view.kind === "queue" && sort.key === "added";
  return filtered.sort((a, b) => {
    if (byQueue) return a.position - b.position;
    if (sort.key === "name") return compareNames(a.fileName, b.fileName) * sort.dir;
    // Items in one batch can share a timestamp. Keep part 2 before part 10 even in newest-first order.
    if (sort.key === "added" && a.addedAt === b.addedAt) return compareNames(a.fileName, b.fileName);
    const va = val(a);
    const vb = val(b);
    return (va < vb ? -1 : va > vb ? 1 : 0) * sort.dir;
  });
}

export function counts(st: AppState) {
  const c = { all: 0, unfinished: 0, finished: 0, active: 0, failed: 0, trash: 0, byCategory: {} as Record<string, number>, byQueue: {} as Record<string, number> };
  for (const i of Object.values(st.items)) {
    if (i.trashed) {
      c.trash++;
      continue;
    }
    c.all++;
    if (i.status === "completed") c.finished++;
    else c.unfinished++;
    if (isActive(i.status) || i.status === "queued") c.active++;
    if (i.status === "failed") c.failed++;
    c.byCategory[i.category] = (c.byCategory[i.category] ?? 0) + 1;
    if (i.queueId) c.byQueue[i.queueId] = (c.byQueue[i.queueId] ?? 0) + 1;
  }
  return c;
}
