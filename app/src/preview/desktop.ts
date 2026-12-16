// A development desktop around the actual app. All windows share its existing
// in-memory demo backend, just like the public website demo.
import type { DemoHost } from "../lib/demoHost";

const desktop = document.querySelector<HTMLElement>("#desktop")!;
const query = new URLSearchParams(location.search);
const sizes: Record<string, [number, number]> = {
  addurl: [600, 300], capture: [600, 440], batch: [820, 600],
  video: [680, 640], complete: [500, 300],
  progress: [700, 420], torrent: [680, 600], torrentfiles: [680, 560], model: [760, 680],
  tools: [640, 600], mini: [360, 220], dropzone: [112, 112],
};
const frames = new Set<HTMLIFrameElement>();
let z = 1;
let cascade = 0;
let main: HTMLIFrameElement;

function front(frame: HTMLIFrameElement) {
  if (frame === main) return;
  frame.style.zIndex = String(++z);
}

function clamp(frame: HTMLIFrameElement, x: number, y: number) {
  frame.style.left = `${Math.max(8 - frame.offsetWidth + 80, Math.min(innerWidth - 80, x))}px`;
  frame.style.top = `${Math.max(8, Math.min(innerHeight - 44, y))}px`;
}

function wire(frame: HTMLIFrameElement) {
  const child = frame.contentWindow;
  const doc = frame.contentDocument;
  if (!child || !doc) return;
  // Keep a dropped file from navigating away from the app.
  for (const type of ["dragover", "drop"]) child.addEventListener(type, (event) => event.preventDefault());
  child.addEventListener("pointerdown", (event) => {
    front(frame);
    // Targets belong to the iframe realm, so parent-realm instanceof checks fail.
    const target = event.target as Element | null;
    if (frame === main || event.button !== 0 || !event.isPrimary || target?.nodeType !== Node.ELEMENT_NODE) return;
    const region = target.closest<HTMLElement>("[data-tauri-drag-region]");
    if (!region || target.closest("button, input, textarea, a")) return;
    event.preventDefault();
    const startX = event.screenX, startY = event.screenY;
    const left = frame.offsetLeft, top = frame.offsetTop;
    region.setPointerCapture(event.pointerId);
    const move = (next: PointerEvent) => clamp(frame, left + next.screenX - startX, top + next.screenY - startY);
    const stop = () => {
      child.removeEventListener("pointermove", move);
      child.removeEventListener("pointerup", stop);
      child.removeEventListener("pointercancel", stop);
      if (region.hasPointerCapture(event.pointerId)) region.releasePointerCapture(event.pointerId);
    };
    child.addEventListener("pointermove", move);
    child.addEventListener("pointerup", stop);
    child.addEventListener("pointercancel", stop);
  }, true);
}

function reveal(frame: HTMLIFrameElement, isMain: boolean) {
  const start = performance.now();
  const check = () => {
    if (!frame.isConnected) return;
    const doc = frame.contentDocument;
    const ready = doc?.querySelector(isMain ? ".win" : ".wframe");
    if (!ready && performance.now() - start < 10_000) {
      window.setTimeout(check, 40);
      return;
    }
    const show = () => {
      const root = doc?.documentElement;
      if (!frame.isConnected || frame.contentDocument !== doc || !root) return;
      frame.classList.remove("preview-frame--pending");
      if (isMain) {
        document.querySelector(".preview-loading")?.remove();
        const sync = () => { document.documentElement.dataset.theme = root.dataset.theme; };
        sync();
        new MutationObserver(sync).observe(root, { attributes: true, attributeFilter: ["data-theme"] });
        const first = query.get("open");
        if (first) host.open(first);
      }
      frame.contentWindow?.focus();
    };
    if (doc?.fonts) void doc.fonts.ready.then(show);
    else show();
  };
  check();
}

function create(hash: string, isMain = false) {
  const frame = document.createElement("iframe");
  const kind = hash.split("/")[0];
  frame.className = `preview-frame preview-frame--${isMain ? "main" : "window"} preview-frame--pending`;
  frame.dataset.route = hash;
  frame.title = isMain ? "Prism download manager" : `Prism ${kind} window`;
  const params = isMain ? new URLSearchParams(query) : new URLSearchParams();
  params.delete("open");
  params.set("theme", main?.contentDocument?.documentElement.dataset.theme ?? query.get("theme") ?? "dark");
  params.set("glass", query.get("glass") ?? "liquid-glass");
  params.set("ext", "1");
  params.set("lastseen", "99.0.0");
  if (isMain && !params.has("select")) params.set("select", "demo0");
  frame.src = `/index.html?${params}#/${hash}`;
  if (!isMain) {
    const [idealWidth, idealHeight] = sizes[kind] ?? [720, 560];
    const width = Math.max(280, Math.min(idealWidth, innerWidth - 32));
    const height = Math.max(220, Math.min(idealHeight, innerHeight - 32));
    frame.style.width = `${width}px`;
    frame.style.height = `${height}px`;
    frame.style.left = `${Math.max(16, Math.min(innerWidth - width - 16, (innerWidth - width) / 2 + cascade * 22))}px`;
    frame.style.top = `${Math.max(16, Math.min(innerHeight - height - 16, (innerHeight - height) / 2 + cascade * 22))}px`;
    cascade = (cascade + 1) % 5;
    front(frame);
  }
  frame.addEventListener("load", () => { wire(frame); reveal(frame, isMain); });
  frames.add(frame);
  desktop.append(frame);
  return frame;
}

const host: DemoHost = {
  open(hash) {
    // Keep old links on the same per-download window as the progress route.
    if (hash.startsWith("details/")) hash = `progress/${hash.slice("details/".length)}`;
    for (const frame of frames) {
      if (frame !== main && frame.dataset.route === hash) {
        front(frame);
        frame.contentWindow?.focus();
        return;
      }
    }
    create(hash);
  },
  close(child) {
    for (const frame of frames) {
      if (frame === main || frame.contentWindow !== child) continue;
      frames.delete(frame);
      frame.remove();
      const remaining = [...frames].sort((a, b) => Number(b.style.zIndex) - Number(a.style.zIndex));
      remaining[0]?.contentWindow?.focus();
      return;
    }
  },
};
(window as Window & { __prismDemoHost?: DemoHost }).__prismDemoHost = host;
main = create("", true);

window.addEventListener("resize", () => {
  for (const frame of frames) {
    if (frame === main) continue;
    const [width, height] = sizes[frame.dataset.route?.split("/")[0] ?? ""] ?? [720, 560];
    frame.style.width = `${Math.max(280, Math.min(width, innerWidth - 32))}px`;
    frame.style.height = `${Math.max(220, Math.min(height, innerHeight - 32))}px`;
    clamp(frame, frame.offsetLeft, frame.offsetTop);
  }
});
