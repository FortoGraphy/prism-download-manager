import type { ConnectedBrowserInfo, IntegrationStatus } from "./api";
import { versionNewer } from "./version";

/** Firefox-based browsers: Firefox's extension, from Firefox Add-ons. */
export const FIREFOX_FAMILY = ["firefox", "zen", "waterfox"] as const;

const BROWSER_FAMILY_FALLBACK: Record<string, string> = {
  zen: "firefox",
  waterfox: "firefox",
  helium: "chromium",
  thorium: "chromium",
};

/**
 * Settings › Browser integration offers Repair when no extension has connected, the browser
 * runs an older one, or any installed browser's helper registration is missing or belongs to
 * another Prism copy (its row says "Needs repair") — also while another browser is connected.
 */
export function needsRepair(status: IntegrationStatus | null): boolean {
  if (!status?.extensionConnected || status.extensionOutdated) return true;
  return status.browsers.some((b) => b.installed && b.supported !== false && !(b.registered && b.pointsToThisHost));
}

/**
 * Looks up a browser's live check-in entry in `status.connectedBrowsers`, falling back to
 * family aliases for browsers the extension reports under a shared family id (`zen`/`waterfox`
 * report as `firefox`; `helium`/`thorium` may report as `chromium`).
 */
export function findConnectedBrowser(status: IntegrationStatus | null, browser: string): ConnectedBrowserInfo | undefined {
  const list = status?.connectedBrowsers;
  if (!list?.length) return undefined;
  const id = browser.trim().toLowerCase();
  const exact = list.find((cb) => cb.browser.trim().toLowerCase() === id);
  if (exact) return exact;
  const fallback = BROWSER_FAMILY_FALLBACK[id];
  if (!fallback) return undefined;
  return list.find((cb) => cb.browser.trim().toLowerCase() === fallback);
}

/** True when any connected browser runs the store build (`installType === "normal"`). */
export function hasStoreExtension(status: IntegrationStatus | null, connectedFallback: boolean): boolean {
  const list = status?.connectedBrowsers;
  if (list && list.length > 0) {
    return list.some((cb) => cb.connected && cb.installType === "normal");
  }
  return connectedFallback && status?.extensionInstallType === "normal";
}

export interface BrowserConnectState {
  /** Whether the currently selected browser is connected. */
  connected: boolean;
  /** Active install type of the currently selected browser (`null` when disconnected). */
  installType: string | null;
  /** Whether the selected browser runs an outdated non-store extension. */
  outdated: boolean;
  /** Show Step 1 ("Remove the Prism you added by hand") above the store steps. */
  showRemoveManual: boolean;
  /** Actively waiting for the store version to replace an outdated or store-migration manual copy. */
  waitingForStore: boolean;
  /** Bottom status bar state in `BrowserConnect`. */
  statusKind: "hidden" | "connected" | "waiting" | "waiting-store";
}

/**
 * Derives `BrowserConnect`'s display state for the currently selected browser, preferring
 * per-browser `connectedBrowsers` entries over the legacy global fields so one browser's
 * install type never corrupts another's status.
 */
export function resolveBrowserConnectState(params: {
  status: IntegrationStatus | null;
  browser: string;
  connectedFallback: boolean;
  byHand: boolean;
  hideOwnStatus?: boolean;
  requireStore?: boolean;
}): BrowserConnectState {
  const { status, browser, connectedFallback, byHand, hideOwnStatus, requireStore } = params;
  const id = browser.trim().toLowerCase();
  const firefox = (FIREFOX_FAMILY as readonly string[]).includes(id);
  const hasPerBrowser = (status?.connectedBrowsers?.length ?? 0) > 0;

  let connected: boolean;
  let installType: string | null;
  let outdated: boolean;

  if (hasPerBrowser) {
    const entry = findConnectedBrowser(status, id);
    connected = !!entry?.connected;
    installType = connected ? (entry?.installType ?? null) : null;
    const managed = installType === "normal" || installType === "admin";
    outdated = connected && !managed && !!entry?.version && !!status?.appVersion && versionNewer(status.appVersion, entry.version);
  } else {
    connected = connectedFallback;
    installType = connected ? (status?.extensionInstallType ?? null) : null;
    outdated = connected && !!status?.extensionOutdated;
  }

  const showRemoveManual = !firefox && !byHand && connected && installType === "development";
  const waitingForStore = showRemoveManual && (outdated || !!requireStore);

  let statusKind: BrowserConnectState["statusKind"];
  if (hideOwnStatus && !status) {
    statusKind = "hidden";
  } else if (connected && !waitingForStore) {
    statusKind = hideOwnStatus ? "hidden" : "connected";
  } else if (waitingForStore) {
    statusKind = "waiting-store";
  } else {
    statusKind = "waiting";
  }

  return { connected, installType, outdated, showRemoveManual, waitingForStore, statusKind };
}
