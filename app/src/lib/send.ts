// Prism Send: files, folders and text to nearby devices on the same network. The service runs
// in Rust (crates/prism-send) while the Prism Send window is open; this is its typed bridge and
// the words the window uses.

import type { IconName } from "../design/icons";
import { inTauri, onAppEvent } from "./api";
import { formatBytes } from "./format";
import { t } from "./i18n";

export type DeviceType = "mobile" | "desktop" | "web" | "headless" | "server" | "other";

export interface SendDevice {
  id: string;
  alias: string;
  model: string | null;
  deviceType: DeviceType;
  ip: string;
  port: number;
  https: boolean;
  fingerprint: string;
  /** Its certificate proved who it is. */
  verified: boolean;
  /** Another Prism (big files go over several connections). */
  prism: boolean;
  favourite: boolean;
  manual: boolean;
  lastSeen: number;
}

export interface PeerRef {
  id: string;
  alias: string;
  deviceType: DeviceType;
  prism: boolean;
}

export type TransferState = "preparing" | "waiting" | "needPin" | "sending" | "done" | "partial" | "declined" | "busy" | "failed" | "cancelled";
export type FileState = "waiting" | "moving" | "done" | "skipped" | "failed";

export interface TransferFile {
  id: string;
  name: string;
  size: number;
  done: number;
  state: FileState;
  path: string | null;
}

export interface Transfer {
  peerIp?: string;
  id: string;
  direction: "in" | "out";
  device: PeerRef;
  state: TransferState;
  files: TransferFile[];
  fileCount: number;
  total: number;
  done: number;
  speed: number;
  error: string | null;
  startedAt: number;
  finishedAt: number | null;
  fast: boolean;
  folder: string | null;
  text: string | null;
}

export interface IncomingRequest {
  id: string;
  device: PeerRef;
  ip: string;
  verified: boolean;
  files: { id: string; name: string; size: number; fileType: string }[];
  fileCount: number;
  total: number;
  folder: string;
  freeSpace: number | null;
  at: number;
}

export interface TextMessage {
  id: string;
  device: PeerRef;
  text: string;
  at: number;
}

export interface HistoryEntry {
  id: string;
  direction: "in" | "out";
  device: string;
  at: number;
  names: string[];
  fileCount: number;
  total: number;
  text: string | null;
  folder: string | null;
  paths: string[];
  ok: boolean;
}

export interface NetInterface {
  linkMbps?: number;
  name: string;
  ip: string;
  prefix: number;
  kind: "wifi" | "wired" | "vpn" | "virtual" | "other";
}

export interface SendStatus {
  running: boolean;
  alias: string;
  fingerprint: string;
  port: number;
  https: boolean;
  interfaces: NetInterface[];
  multicast: boolean;
  problem: string | null;
  detail: string | null;
  otherPort: boolean;
  pin: boolean;
  presets: { name: string; color: string }[];
  loopback: boolean;
  scanning: boolean;
}

export type SendEvent =
  | { type: "status"; payload: SendStatus }
  | { type: "devices"; payload: SendDevice[] }
  | { type: "routeChanged"; payload: string }
  | { type: "request"; payload: IncomingRequest }
  | { type: "requestClosed"; payload: { id: string; reason: string } }
  | { type: "message"; payload: TextMessage }
  | { type: "transfer"; payload: Transfer }
  | { type: "received"; payload: { transferId: string; path: string; from: string } }
  | { type: "needPin"; payload: { transferId: string; device: string; wrong: boolean } }
  | { type: "history"; payload: HistoryEntry[] };

export interface SendSnapshot {
  status: SendStatus;
  devices: SendDevice[];
  transfers: Transfer[];
  history: HistoryEntry[];
  request: IncomingRequest | null;
  folder: string;
}

export type SendItem = { kind: "path"; value: string } | { kind: "text"; value: string };

export interface PathInfo {
  path: string;
  name: string;
  size: number;
  folder: boolean;
  files: number;
  missing: boolean;
}

export interface SendSettingsPatch {
  alias?: string;
  pin?: string;
  fast?: boolean;
  folder?: string;
  addToList?: boolean;
}

type Backend = {
  invoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T>;
  subscribe(handler: (e: SendEvent) => void): () => void;
};

let backend: Promise<Backend> | null = null;

/** The app's commands, or (browser preview) a small demo with made-up devices. */
function get(): Promise<Backend> {
  if (!backend) {
    backend = inTauri
      ? import("@tauri-apps/api/core").then(({ invoke }) => ({
          invoke: <T,>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args),
          subscribe: () => () => {},
        }))
      : import("./sendDemo").then((m) => m.demo);
  }
  return backend;
}

const call = async <T,>(cmd: string, args?: Record<string, unknown>) => (await get()).invoke<T>(cmd, args);

export const send = {
  start: () => call<SendSnapshot>("send_start"),
  stop: () => call<void>("send_stop"),
  update: (patch: SendSettingsPatch) => call<SendSnapshot>("send_update", { patch }),
  setFavourite: (fingerprint: string, alias: string, on: boolean) => call<SendSnapshot>("send_set_favourite", { fingerprint, alias, on }),
  refresh: () => call<void>("send_refresh"),
  checkRoute: (id: string) => call<RouteStatus>("send_check_route", { id }),
  addDevice: (address: string) => call<SendDevice>("send_add_device", { address }),
  removeDevice: (id: string) => call<void>("send_remove_device", { id }),
  items: (devices: string[], items: SendItem[], endpoints?: string[]) => call<string[]>("send_items", { devices, items, endpoints }),
  pin: (transfer: string, pin: string | null) => call<void>("send_pin", { transfer, pin }),
  cancel: (transfer: string) => call<void>("send_cancel", { transfer }),
  respond: (request: string, accept: boolean, files: string[] | null, remember: boolean) => call<void>("send_respond", { request, accept, files, remember }),
  clearHistory: () => call<void>("send_clear_history"),
  inspect: (paths: string[]) => call<PathInfo[]>("send_inspect", { paths }),
  /** Opens the Prism Send window (with files to send). */
  open: (paths?: string[]) => call<void>("open_send", { paths: paths ?? null }),
};

/** Events from the service, for the Prism Send window. */
export async function onSendEvent(handler: (e: SendEvent) => void): Promise<() => void> {
  if (inTauri) return onAppEvent<SendEvent>("send-event", handler);
  return (await get()).subscribe(handler);
}

// ---- words and pictures ---------------------------------------------------------------------

export function deviceIcon(type: DeviceType): IconName {
  switch (type) {
    case "mobile":
      return "phone";
    case "web":
      return "browser";
    case "headless":
    case "server":
      return "hard-drive";
    default:
      return "monitor";
  }
}

const SPECTRUM = ["#8b7bff", "#6a8cff", "#46a8ff", "#2fcbe6", "#2ed3a9", "#7ad66a", "#f2c14e", "#ff7f8f"];

/** A device's colour: its ready-made name's, or one picked from its name. */
export function beamColor(alias: string, presets: { name: string; color: string }[]): string {
  const preset = presets.find((p) => p.name.toLowerCase() === alias.trim().toLowerCase());
  if (preset) return preset.color;
  let h = 0;
  for (const ch of alias) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return SPECTRUM[h % SPECTRUM.length];
}

export type RouteChoice = "ethernet" | "network";
export interface RouteStatus {
  ethernet: string | null;
  network: string | null;
  incoming: boolean;
  incomingNetwork: string | null;
}

/** Do not identify a network as Wi-Fi if multiple adapters match the destination. */
export function pathName(ip: string, interfaces: NetInterface[]): string {
  if (ip.startsWith("169.254.")) return "Ethernet";
  const ipv4 = (s: string) => s.split(".").reduce((n, v) => (n << 8) | Number(v), 0);
  if (!/^\d+\.\d+\.\d+\.\d+$/.test(ip)) return t("Network");
  const routes = interfaces.filter((i) => i.prefix > 0 && i.prefix <= 32 && ((ipv4(i.ip) ^ ipv4(ip)) >>> (32 - i.prefix)) === 0);
  return routes.length === 1 && routes[0].kind === "wifi" ? t("Wi‑Fi") : t("Network");
}

/** An explicit selection must never silently switch networks. */
export function selectedRoute(paths: RouteStatus, preferred?: RouteChoice): RouteChoice {
  return preferred ?? (paths.ethernet || (!paths.network && paths.incoming) ? "ethernet" : "network");
}

export function directionLabel(outgoing: boolean, incoming: boolean) {
  if (outgoing && incoming) return t("Send and receive");
  if (outgoing) return t("Send only");
  return incoming ? t("Receive only") : t("not connected");
}

export function networkLabel(i: NetInterface | undefined): string {
  if (!i) return "";
  const kind = i.kind === "wifi" ? t("Wi‑Fi") : i.kind === "wired" ? t("Cable") : i.kind === "vpn" ? t("VPN") : t("Network");
  return `${kind} · ${i.ip}`;
}

/** Why something didn't work, from the service's codes. */
export function sendProblem(code: string | null | undefined, device = ""): string {
  switch (code) {
    case "noNetwork":
      return t("This computer isn’t connected to a network. Connect to Wi‑Fi or a cable, then the devices nearby show up.");
    case "portBusy":
      return t("Prism Send couldn’t start: another app is using its network port.");
    case "declined":
      return t("{device} declined.", { device });
    case "busy":
      return t("{device} is busy with another transfer. Try again in a moment.", { device });
    case "pinRequired":
    case "wrongPin":
      return t("The PIN wasn’t right.");
    case "tooManyRequests":
      return t("Too many wrong PINs. Wait a minute, then try again.");
    case "unreachable":
      return t("{device} can’t be reached. Is it on the same network, with its app open?", { device });
    case "timeout":
      return t("{device} didn’t answer in time.", { device });
    case "connectionLost":
      return t("The connection to {device} broke off.", { device });
    case "identityChanged":
      return t("{device} isn’t the device it was before, so nothing was sent. Refresh the list and try again.", { device });
    case "otherDiskFull":
      return t("{device} has no room left for the files.", { device });
    case "diskFull":
      return t("There’s no room left on this computer’s disk.");
    case "fileMissing":
      return t("A file to send isn’t there any more.");
    case "readFailed":
      return t("A file to send couldn’t be read.");
    case "tooManyFiles":
      return t("Too many files at once: 50,000 at most.");
    case "otherDeviceError":
      return t("{device} stopped the transfer.", { device });
    case "cancelledByOther":
      return t("{device} cancelled.", { device });
    case "someFailed":
      return t("Some files didn’t arrive.");
    case "notCompatible":
      return t("{device} answered in a way Prism doesn’t understand.", { device });
    case "noDevice":
      return t("That device isn’t in the list any more.");
    case "notRunning":
      return t("Prism Send isn’t running.");
    case "nothingToSend":
      return t("There’s nothing to send.");
    case "badAddress":
      return t("That isn’t an address. Type it like 192.168.1.20.");
    case "itsMe":
      return t("That’s this computer.");
    case "emptyName":
      return t("The name can’t be empty.");
    case "pinTooLong":
      return t("The PIN can be 32 characters at most.");
    case "noFingerprint":
      return t("This device can’t be remembered: it didn’t prove who it is.");
    default:
      return t("Something went wrong.");
  }
}

/** One line under a transfer. */
export function transferLine(tr: Transfer): string {
  const device = tr.device.alias;
  const pct = tr.total > 0 ? Math.min(100, Math.floor((tr.done / tr.total) * 100)) : 0;
  switch (tr.state) {
    case "preparing":
      return t("Getting the files ready…");
    case "waiting":
      return t("Waiting for {device} to accept…", { device });
    case "needPin":
      return t("{device} asks for a PIN.", { device });
    case "sending":
      return tr.direction === "out" ? t("Sending… {percent}%", { percent: pct }) : t("Receiving… {percent}%", { percent: pct });
    case "done":
      if (tr.text != null) return t("Text sent");
      return tr.direction === "out" ? t("Sent · {size}", { size: formatBytes(tr.total) }) : t("Received · {size}", { size: formatBytes(tr.total) });
    case "partial":
      return sendProblem(tr.error ?? "someFailed", device);
    case "cancelled":
      return tr.error ? sendProblem(tr.error, device) : t("Cancelled");
    default:
      return sendProblem(tr.error, device);
  }
}

export function filesSummary(count: number, total: number): string {
  return count === 1 ? t("1 file · {size}", { size: formatBytes(total) }) : t("{count} files · {size}", { count, size: formatBytes(total) });
}

/** A link in a received text: offered to open or download. */
export function firstUrl(text: string): string | null {
  const m = text.match(/https?:\/\/[^\s<>"']+/i);
  return m ? m[0].replace(/[),.;:!?]+$/, "") : null;
}

export const isActive = (s: TransferState) => s === "preparing" || s === "waiting" || s === "needPin" || s === "sending";
