// Prism Send in the browser preview (design reviews, screenshots): made-up devices nearby and
// transfers that move. `?send=request` / `?send=message` show what an incoming request or text
// looks like. Never used inside the app.

import type { HistoryEntry, IncomingRequest, SendDevice, SendEvent, SendItem, SendSnapshot, SendStatus, Transfer } from "./send";

const PRESETS = [
  ["Pink Beam", "#ec4899"],
  ["White Beam", "#e5e7eb"],
  ["Blue Beam", "#3b82f6"],
  ["Violet Beam", "#8b5cf6"],
  ["Green Beam", "#22c55e"],
  ["Amber Beam", "#f59e0b"],
  ["Coral Beam", "#fb7185"],
  ["Teal Beam", "#14b8a6"],
  ["Gold Beam", "#eab308"],
  ["Silver Beam", "#94a3b8"],
  ["Ruby Beam", "#e11d48"],
  ["Indigo Beam", "#6366f1"],
  ["Cyan Beam", "#06b6d4"],
  ["Lime Beam", "#84cc16"],
  ["Orange Beam", "#f97316"],
  ["Red Beam", "#ef4444"],
  ["Mint Beam", "#34d399"],
  ["Lilac Beam", "#c084fc"],
  ["Rose Beam", "#f43f5e"],
  ["Azure Beam", "#0ea5e9"],
].map(([name, color]) => ({ name, color }));

const now = Date.now();
const listeners = new Set<(e: SendEvent) => void>();
const emit = (e: SendEvent) => listeners.forEach((l) => l(e));

const status: SendStatus = {
  running: false,
  alias: "Pink Beam",
  fingerprint: "DEMO",
  port: 53317,
  https: true,
  interfaces: [{ name: "Wi-Fi", ip: "192.168.1.23", prefix: 24, kind: "wifi" }],
  multicast: true,
  problem: null,
  detail: null,
  otherPort: false,
  pin: false,
  presets: PRESETS,
  loopback: false,
  scanning: false,
};

const device = (id: string, alias: string, extra: Partial<SendDevice>): SendDevice => ({
  id,
  alias,
  model: null,
  deviceType: "desktop",
  ip: "192.168.1.40",
  port: 53317,
  https: true,
  fingerprint: id,
  verified: true,
  prism: true,
  favourite: false,
  manual: false,
  lastSeen: now,
  ...extra,
});

let devices: SendDevice[] = [
  device("A1", "Blue Beam", { ip: "192.168.1.31", model: "Prism" }),
  device("B2", "Pixel 9", { ip: "192.168.1.52", deviceType: "mobile", model: "Google Pixel", prism: false }),
  device("C3", "Gold Beam", { ip: "192.168.1.18", model: "Prism", favourite: true }),
];

const history: HistoryEntry[] = [
  { id: "h1", direction: "in", device: "Pixel 9", at: now - 26 * 60_000, names: ["IMG_2041.jpg", "IMG_2042.jpg"], fileCount: 12, total: 48_300_000, text: null, folder: "C:\\Users\\you\\Downloads\\Prism Send", paths: [], ok: true },
  { id: "h2", direction: "out", device: "Blue Beam", at: now - 3 * 3600_000, names: ["Prism-1.4.0-setup.exe"], fileCount: 1, total: 18_025_286, text: null, folder: null, paths: [], ok: true },
  { id: "h3", direction: "in", device: "Gold Beam", at: now - 26 * 3600_000, names: [], fileCount: 0, total: 41, text: "https://prismdl.site — try this one", folder: null, paths: [], ok: true },
];

const transfers = new Map<string, Transfer>();

function snapshot(): SendSnapshot {
  return { status: { ...status }, devices, transfers: [...transfers.values()], history, request: null, folder: "C:\\Users\\you\\Downloads\\Prism Send" };
}

function run(tr: Transfer) {
  transfers.set(tr.id, tr);
  emit({ type: "transfer", payload: { ...tr } });
  window.setTimeout(() => {
    tr.state = "sending";
    const step = Math.max(1, Math.round(tr.total / 24));
    const timer = window.setInterval(() => {
      if (tr.state !== "sending") return window.clearInterval(timer);
      tr.done = Math.min(tr.total, tr.done + step);
      tr.speed = tr.fast ? 96_000_000 : 41_000_000;
      if (tr.done >= tr.total) {
        tr.state = "done";
        tr.finishedAt = Date.now();
        tr.speed = 0;
        tr.files = tr.files.map((f) => ({ ...f, done: f.size, state: "done" }));
        window.clearInterval(timer);
      }
      emit({ type: "transfer", payload: { ...tr } });
    }, 250);
  }, 1200);
}

function demoRequest(): IncomingRequest {
  return {
    id: "req1",
    device: { id: "B2", alias: "Pixel 9", deviceType: "mobile", prism: false },
    ip: "192.168.1.52",
    verified: true,
    files: [
      { id: "f1", name: "IMG_3101.jpg", size: 3_402_118, fileType: "image/jpeg" },
      { id: "f2", name: "IMG_3102.jpg", size: 3_118_772, fileType: "image/jpeg" },
      { id: "f3", name: "VID_3103.mp4", size: 81_240_660, fileType: "video/mp4" },
    ],
    fileCount: 3,
    total: 87_761_550,
    folder: "C:\\Users\\you\\Downloads\\Prism Send",
    freeSpace: 412_000_000_000,
    at: Date.now(),
  };
}

export const demo = {
  subscribe(handler: (e: SendEvent) => void) {
    listeners.add(handler);
    return () => listeners.delete(handler);
  },
  async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    switch (cmd) {
      case "send_start": {
        status.running = true;
        const ask = new URLSearchParams(location.search).get("send");
        if (ask === "request") window.setTimeout(() => emit({ type: "request", payload: demoRequest() }), 900);
        if (ask === "message")
          window.setTimeout(
            () => emit({ type: "message", payload: { id: "m1", device: { id: "A1", alias: "Blue Beam", deviceType: "desktop", prism: true }, text: "https://example.com/files/holiday-photos.zip", at: Date.now() } }),
            900,
          );
        return snapshot() as T;
      }
      case "send_stop":
        status.running = false;
        return undefined as T;
      case "send_update": {
        const patch = args.patch as { alias?: string; pin?: string };
        if (patch.alias) status.alias = patch.alias;
        if (patch.pin !== undefined) status.pin = !!patch.pin;
        emit({ type: "status", payload: { ...status } });
        return snapshot() as T;
      }
      case "send_set_favourite":
        devices = devices.map((d) => (d.fingerprint === args.fingerprint ? { ...d, favourite: !!args.on } : d));
        emit({ type: "devices", payload: devices });
        return snapshot() as T;
      case "send_check_route": {
        const ip = devices.find((d) => d.id === args.id)?.ip ?? null;
        const direct = ip?.startsWith("169.254.");
        return { ethernet: direct ? ip : null, network: direct ? null : ip, incoming: !!direct, incomingNetwork: direct ? null : ip } as T;
      }
      case "send_refresh":
        emit({ type: "status", payload: { ...status, scanning: true } });
        window.setTimeout(() => emit({ type: "status", payload: { ...status, scanning: false } }), 2200);
        return undefined as T;
      case "send_add_device": {
        const address = String(args.address ?? "");
        if (!/^\d+\.\d+\.\d+\.\d+(:\d+)?$/.test(address.trim())) throw "badAddress";
        throw "unreachable";
      }
      case "send_remove_device":
        devices = devices.filter((d) => d.id !== args.id);
        emit({ type: "devices", payload: devices });
        return undefined as T;
      case "send_items": {
        const ids: string[] = [];
        const items = args.items as SendItem[];
        for (const id of args.devices as string[]) {
          const d = devices.find((x) => x.id === id);
          if (!d) continue;
          const text = items.length === 1 && items[0].kind === "text" ? items[0].value : null;
          const files = items.map((it, i) => ({ id: `f${i}`, name: it.kind === "text" ? "Text.txt" : (it.value.split(/[\\/]/).pop() ?? it.value), size: it.kind === "text" ? it.value.length : 24_000_000 + i * 7_000_000, done: 0, state: "waiting" as const, path: null }));
          const tr: Transfer = {
            id: `t${Date.now()}${id}`,
            direction: "out",
            peerIp: (args.endpoints as string[] | undefined)?.[ids.length] || d.ip,
            device: { id: d.id, alias: d.alias, deviceType: d.deviceType, prism: d.prism },
            state: "waiting",
            files,
            fileCount: files.length,
            total: files.reduce((s, f) => s + f.size, 0),
            done: 0,
            speed: 0,
            error: null,
            startedAt: Date.now(),
            finishedAt: null,
            fast: d.prism,
            folder: null,
            text,
          };
          ids.push(tr.id);
          run(tr);
        }
        return ids as T;
      }
      case "send_cancel": {
        const tr = transfers.get(String(args.transfer));
        if (tr) {
          tr.state = "cancelled";
          tr.finishedAt = Date.now();
          emit({ type: "transfer", payload: { ...tr } });
        }
        return undefined as T;
      }
      case "send_respond":
        emit({ type: "requestClosed", payload: { id: String(args.request), reason: args.accept ? "accepted" : "declined" } });
        return undefined as T;
      case "send_clear_history":
        history.length = 0;
        emit({ type: "history", payload: [] });
        return undefined as T;
      case "send_inspect":
        return (args.paths as string[]).map((p, i) => ({ path: p, name: p.split(/[\\/]/).pop() ?? p, size: 12_000_000 * (i + 1), folder: false, files: 1, missing: false })) as T;
      default:
        return undefined as T;
    }
  },
};
