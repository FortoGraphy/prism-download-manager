// Prism on a server (`crates/prism-server`): the interface runs in a web browser and talks to the
// core over HTTP. The main window is the page itself; the dialogs the desktop app opens as windows
// (Download File, video, details, …) open as frames over it, as on the website's live demo.
//
// The server marks the page it serves (`window.__PRISM_SERVER__`). Commands go to
// `POST /api/invoke/<command>`; the core's events come from one `EventSource` on `/api/events`
// that the main page keeps and shares with its dialogs (a browser allows only a few connections
// to one server at a time).

import type { CoreEvent } from "./types";

interface ServerWindow extends Window {
  __PRISM_SERVER__?: { version: string };
  __prismServerHost?: ServerHost;
}

/** True when the page was served by `prism-server`. */
export const inServer =
  typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window) && !!(window as ServerWindow).__PRISM_SERVER__;

/** Said for what only the desktop app can do (as `NOT_ON_SERVER` in the server's commands.rs). */
export const NOT_ON_SERVER = "Not available when Prism runs on a server";

// The styles for phones and the sign-in page apply to a page served by Prism only.
if (inServer) document.documentElement.dataset.server = "";
// A dialog opened over a phone's whole screen (see `place` below) takes the phone's layout.
if (inServer && (window.frameElement as HTMLElement | null)?.classList.contains("is-full")) {
  document.documentElement.dataset.full = "";
}

// ----- the account (crates/prism-server/src/auth.rs) ----------------------------------------

export interface AuthState {
  /** An account exists (else the page offers to create one). */
  account: boolean;
  signedIn: boolean;
  user?: string | null;
  /** Signing in is off (a proxy in front asks for a password). */
  noAuth: boolean;
}

/** The version of the server that served the page. */
export const serverVersion = () => (inServer ? (window as ServerWindow).__PRISM_SERVER__?.version : undefined);

let currentUser: string | null = null;

/** The signed-in account's name (once `authState` found it). */
export const signedInUser = () => currentUser;

export async function authState(): Promise<AuthState> {
  const res = await fetch("/api/auth/state", { credentials: "same-origin", cache: "no-store" });
  if (!res.ok) throw new Error(`${res.status}`);
  const state = (await res.json()) as AuthState;
  currentUser = state.signedIn ? (state.user ?? null) : null;
  return state;
}

/** POSTs to the account's routes. Rejects with the server's code (`auth:wrong`, `auth:wait:42`, …)
 *  or `network`. */
async function authPost(path: string, body: Record<string, unknown>): Promise<void> {
  let res: Response;
  try {
    res = await fetch(`/api/auth/${path}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-prism-request": "1" },
      body: JSON.stringify(body),
      credentials: "same-origin",
    });
  } catch {
    throw "network";
  }
  if (res.ok) return;
  const err = await res.json().catch(() => ({}) as { error?: string });
  throw (err as { error?: string }).error ?? `${res.status}`;
}

export const createAccount = (user: string, password: string, code: string, remember: boolean) =>
  authPost("setup", { user, password, code, remember });
export const signIn = (user: string, password: string, remember: boolean) => authPost("login", { user, password, remember });
export const changePassword = (current: string, password: string) => authPost("password", { current, password });

/** Signs out and shows the sign-in page. */
export async function signOut() {
  await authPost("logout", {}).catch(() => undefined);
  toSignIn();
}

/** The session is gone (signed out elsewhere, expired): the main page starts over at "Sign in". */
function toSignIn() {
  try {
    (window.top ?? window).location.reload();
  } catch {
    window.location.reload();
  }
}

/** The main page's windows and event stream, shared by its dialogs. */
interface ServerHost {
  /** Opens (or brings forward) a dialog: `hash` is its route, e.g. `capture/<id>`. */
  open(hash: string): void;
  /** Closes the dialog `frame` runs in. */
  close(frame: Window): void;
  /** How many dialogs of a kind are open. */
  count(kind: string): number;
  /** Each event as the JSON text the server sent (parsed by each frame itself). */
  subscribe(owner: Window, fn: (json: string) => void): () => void;
}

/** Dialog sizes, as `spec()` in src-tauri/src/windows.rs (and WINDOW_SIZES in WindowFrame). */
const SIZES: Record<string, [number, number]> = {
  addurl: [600, 300],
  capture: [600, 440],
  batch: [820, 600],
  video: [680, 640],
  complete: [500, 300],
  details: [760, 600],
  progress: [700, 420],
  torrent: [680, 600],
  model: [760, 680],
  tools: [640, 600],
};

/** At most this many "Download complete" dialogs at once, as MAX_DOWNLOAD_WINDOWS in main.rs. */
const MAX_DOWNLOAD_WINDOWS = 3;

// ----- commands ----------------------------------------------------------------------------

/** A command, answered in the browser when it's about windows, otherwise by the server. Rejects
 *  with the error's text, as Tauri's invoke does. */
export async function serverInvoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  const local = inBrowser(cmd, args);
  if (local) return (await local.value) as T;
  let res: Response;
  try {
    res = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
      method: "POST",
      headers: { "content-type": "application/json", "x-prism-request": "1" },
      body: JSON.stringify(args),
      credentials: "same-origin",
    });
  } catch {
    throw "Prism's server can't be reached";
  }
  if (res.ok) return (await res.json()) as T;
  if (res.status === 401) {
    toSignIn();
    throw "auth";
  }
  const body = await res.text().catch(() => "");
  let message = body || `${res.status} ${res.statusText}`;
  try {
    message = (JSON.parse(body) as { error?: string }).error ?? message;
  } catch {
    /* a plain-text error */
  }
  throw message;
}

/** The commands about windows and this computer's desktop, answered here. */
function inBrowser(cmd: string, args: Record<string, unknown>): { value: unknown } | null {
  switch (cmd) {
    case "open_window": {
      const kind = String(args.kind);
      host().open(args.id ? `${kind}/${String(args.id)}` : kind);
      return { value: undefined };
    }
    case "open_details":
      host().open(`details/${String(args.id)}`);
      return { value: undefined };
    case "open_tools": {
      const r = (args.request ?? {}) as { tab?: string };
      const tab = r.tab === "shrink" ? "shrink" : "convert";
      host().open(`tools/${tab}/${hex(JSON.stringify(r))}`);
      return { value: undefined };
    }
    case "dispose_window":
      host().close(window);
      return { value: undefined };
    // The mini window and the drop zone float over the desktop: a browser has neither.
    case "toggle_mini":
    case "toggle_dropzone":
      return { value: false };
    case "show_main":
      window.top?.focus();
      return { value: undefined };
    // Stopping the server is for its service manager (or `docker stop`).
    case "quit_app":
      return { value: undefined };
    // A finished file opens in a new tab: a browser shows media and PDFs, and saves the rest.
    case "open_item":
      return { value: openTab(`/api/items/${encodeURIComponent(String(args.id))}/file`) };
    case "open_file":
      return { value: openTab(`/api/file?path=${encodeURIComponent(String(args.path))}`) };
  }
  return null;
}

function openTab(url: string) {
  window.open(url, "_blank", "noopener");
}

function hex(text: string): string {
  return Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, "0")).join("");
}

// ----- events --------------------------------------------------------------------------------

/** Subscribe to the core's events. Returns an unsubscribe function. */
export function serverSubscribe(handler: (e: CoreEvent) => void): () => void {
  const off = host().subscribe(window, (json) => handler(JSON.parse(json) as CoreEvent));
  // A closed dialog stops listening.
  window.addEventListener("pagehide", off, { once: true });
  return off;
}

// ----- the host: in the main page ------------------------------------------------------------

/** The main page's host; a dialog uses its page's. A page opened on its own has its own. */
function host(): ServerHost {
  const self = window as ServerWindow;
  if (window.top && window.top !== window) {
    try {
      const top = (window.top as ServerWindow).__prismServerHost;
      if (top) return top;
    } catch {
      /* framed by another site */
    }
  }
  return (self.__prismServerHost ??= createHost());
}

function createHost(): ServerHost {
  const listeners = new Set<{ owner: Window; fn: (json: string) => void }>();
  let source: EventSource | null = null;
  let lost = false;

  const dispatch = (json: string) => {
    for (const l of listeners) {
      if (l.owner.closed) {
        listeners.delete(l);
        continue;
      }
      try {
        l.fn(json);
      } catch (e) {
        console.error(e);
      }
    }
  };

  // After the connection was lost (the server restarted, the network dropped), the events in
  // between are gone: every page gets the state again, as after missed events in the app.
  const resync = async () => {
    try {
      const boot = await serverInvoke<{ items: unknown[]; queues: unknown[]; categories: unknown[]; settings: unknown }>("bootstrap");
      dispatch(JSON.stringify({ type: "itemsAdded", payload: boot.items }));
      dispatch(JSON.stringify({ type: "queuesChanged", payload: boot.queues }));
      dispatch(JSON.stringify({ type: "categoriesChanged", payload: boot.categories }));
      dispatch(JSON.stringify({ type: "settingsChanged", payload: boot.settings }));
    } catch {
      /* the next reconnect tries again */
    }
  };

  const connect = () => {
    if (source) return;
    source = new EventSource("/api/events");
    source.onmessage = (e) => dispatch(e.data as string);
    // The browser reconnects by itself, unless the session is gone: then it's "Sign in".
    source.onerror = () => {
      lost = true;
      void authState().then(
        (s) => !s.signedIn && toSignIn(),
        () => undefined,
      );
    };
    source.onopen = () => {
      if (lost) {
        lost = false;
        void resync();
      }
    };
  };

  const frames: HTMLIFrameElement[] = [];
  let layer: HTMLDivElement | null = null;
  let z = 1;
  let cascade = 0;

  const ensureLayer = () => {
    if (layer) return layer;
    const style = document.createElement("style");
    style.textContent = `
      .server-windows { position: fixed; inset: 0; z-index: 2147483000; pointer-events: none; }
      .server-window {
        position: absolute; border: 0; display: block; background: transparent; color-scheme: normal;
        pointer-events: auto; border-radius: 12px;
        box-shadow: 0 30px 80px -20px rgb(0 0 0 / 0.65), 0 0 0 1px rgb(255 255 255 / 0.06);
        animation: server-window-pop 0.22s cubic-bezier(0.2, 0.8, 0.2, 1) both;
      }
      [data-theme="light"] .server-window { box-shadow: 0 30px 70px -24px rgb(20 24 40 / 0.4), 0 0 0 1px rgb(20 24 40 / 0.08); }
      /* Phones: the whole screen but the notch and the home indicator (a frame gets no
         safe-area insets of its own); the page's colour shows there. */
      .server-window.is-full {
        top: env(safe-area-inset-top); left: env(safe-area-inset-left);
        /* A frame doesn't stretch between its edges: its size is given. */
        width: calc(100% - env(safe-area-inset-left) - env(safe-area-inset-right));
        height: calc(100% - env(safe-area-inset-top) - env(safe-area-inset-bottom));
        border-radius: 0; box-shadow: none; animation-name: server-window-rise;
      }
      .server-windows:has(.is-full) { background: var(--bg-canvas); pointer-events: auto; }
      @keyframes server-window-rise { from { opacity: 0; transform: translateY(24px); } }
      .server-window.is-closing { animation: server-window-shut 0.14s ease-in both; }
      @keyframes server-window-pop { from { opacity: 0; transform: translateY(10px) scale(0.97); } }
      @keyframes server-window-shut { to { opacity: 0; transform: scale(0.97); } }
      @media (prefers-reduced-motion: reduce) { .server-window, .server-window.is-closing { animation: none; } }
    `;
    document.head.appendChild(style);
    layer = document.createElement("div");
    layer.className = "server-windows";
    document.body.appendChild(layer);
    return layer;
  };

  const front = (f: HTMLIFrameElement) => {
    f.style.zIndex = String(++z);
  };

  /** Title bars move their dialog, as in the app (`data-tauri-drag-region`). */
  const wire = (f: HTMLIFrameElement) => {
    const w = f.contentWindow;
    if (!w) return;
    // A file dropped outside the dialog's drop zones must not open in the frame.
    for (const type of ["dragover", "drop"]) w.addEventListener(type, (e) => e.preventDefault());
    w.addEventListener(
      "pointerdown",
      (e) => {
        front(f);
        const t = e.target as Element | null;
        if (f.classList.contains("is-full") || !t?.closest?.("[data-tauri-drag-region]") || t.closest("button")) return;
        const sx = e.screenX;
        const sy = e.screenY;
        const x0 = parseFloat(f.style.left);
        const y0 = parseFloat(f.style.top);
        const move = (ev: PointerEvent) => {
          f.style.left = `${Math.max(80 - f.offsetWidth, Math.min(innerWidth - 80, x0 + ev.screenX - sx))}px`;
          f.style.top = `${Math.max(0, Math.min(innerHeight - 40, y0 + ev.screenY - sy))}px`;
        };
        const up = () => {
          w.removeEventListener("pointermove", move);
          w.removeEventListener("pointerup", up);
        };
        w.addEventListener("pointermove", move);
        w.addEventListener("pointerup", up);
      },
      true,
    );
  };

  const place = (f: HTMLIFrameElement, kind: string) => {
    const [w, h] = SIZES[kind] ?? [720, 560];
    // Phones and narrow windows: the dialog takes the whole page.
    if (w + 16 > innerWidth || h + 16 > innerHeight) {
      f.classList.add("is-full");
      return;
    }
    const x = Math.round((innerWidth - w) / 2) + cascade * 28;
    const y = Math.max(16, Math.round((innerHeight - h) / 2) - 30 + cascade * 28);
    cascade = (cascade + 1) % 5;
    Object.assign(f.style, {
      left: `${Math.min(x, innerWidth - w - 8)}px`,
      top: `${Math.min(y, innerHeight - h - 8)}px`,
      width: `${w}px`,
      height: `${h}px`,
    });
  };

  return {
    open(hash) {
      const kind = hash.split("/")[0];
      // One window per kind and item, as in the app: a second click brings it forward.
      const open = frames.find((f) => f.dataset.hash === hash);
      if (open) return front(open);
      const f = document.createElement("iframe");
      f.className = "server-window";
      f.dataset.hash = hash;
      f.dataset.kind = kind;
      f.title = `Prism: ${kind}`;
      f.src = `${location.pathname}${location.search}#/${hash}`;
      place(f, kind);
      f.addEventListener("load", () => {
        wire(f);
        f.contentWindow?.focus();
      });
      front(f);
      ensureLayer().appendChild(f);
      frames.push(f);
    },
    close(w) {
      const i = frames.findIndex((f) => f.contentWindow === w);
      if (i < 0) return;
      const [f] = frames.splice(i, 1);
      f.classList.add("is-closing");
      setTimeout(() => f.remove(), 150);
      if (!frames.length) cascade = 0;
      window.focus();
    },
    count(kind) {
      return frames.filter((f) => f.dataset.kind === kind).length;
    },
    subscribe(owner, fn) {
      const l = { owner, fn };
      listeners.add(l);
      connect();
      return () => void listeners.delete(l);
    },
  };
}

/** Closes the dialog this page runs in (nothing for the main page). */
export function closeServerWindow() {
  host().close(window);
}

/**
 * The main page opens the windows the desktop app's shell opens for the core's events
 * (`side_effects` in src-tauri/src/main.rs): the Download File, links, video, torrent and model
 * windows, and "Download complete".
 */
export function openWindowsForEvents(
  settings: () => { general: { showCompletionDialog: boolean }; torrents?: { enabled: boolean } } | null,
): () => void {
  const h = host();
  return serverSubscribe((e) => {
    switch (e.type) {
      case "captureRequested":
        return h.open(`capture/${encodeURIComponent(e.payload.id)}`);
      case "batchRequested":
        return h.open(`batch/${encodeURIComponent(e.payload.id)}`);
      case "videoRequested":
        return h.open(`video/${encodeURIComponent(e.payload.id)}`);
      case "openTorrent":
        // Torrents turned off in Settings: no "Add torrent" window.
        if (settings()?.torrents?.enabled === false) return;
        return h.open(`torrent/${hex(e.payload.source)}`);
      case "openModel":
        return h.open(e.payload.source ? `model/${hex(e.payload.source)}` : "model");
      case "completed":
        // A model's files finish one after another: no dialog for each (as in the app).
        if (e.payload.queueId === "huggingface") return;
        if (settings()?.general.showCompletionDialog && h.count("complete") < MAX_DOWNLOAD_WINDOWS) {
          h.open(`complete/${encodeURIComponent(e.payload.id)}`);
        }
        return;
      case "showMain":
        window.focus();
        return;
    }
  });
}

/** A path on the server, typed in (a browser can't browse the server's folders). */
export function askServerPath(message: string, current?: string): string | null {
  const p = window.prompt(message, current ?? "");
  return p?.trim() ? p.trim() : null;
}
