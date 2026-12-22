import { describe, expect, it } from "vitest";
import type { BrowserIntegration, ConnectedBrowserInfo, IntegrationStatus } from "./api";
import { formatAgo, formatDate } from "./format";
import { setLanguage } from "./i18n";
import { findConnectedBrowser, hasStoreExtension, needsRepair, resolveBrowserConnectState } from "./integration";

const row = (browser: string, over: Partial<BrowserIntegration> = {}): BrowserIntegration => ({
  browser,
  installed: true,
  supported: true,
  registered: true,
  pointsToThisHost: true,
  ...over,
});
const cb = (browser: string, over: Partial<ConnectedBrowserInfo> = {}): ConnectedBrowserInfo => ({
  browser,
  lastSeen: Date.UTC(2026, 11, 22, 12, 0, 0),
  connected: true,
  version: "1.4.2",
  installType: "normal",
  transport: "native",
  ...over,
});
const status = (browsers: BrowserIntegration[], over: Partial<IntegrationStatus> = {}): IntegrationStatus => ({
  browsers,
  extensionConnected: true,
  appVersion: "1.4.2",
  ...over,
});

describe("Repair in Settings › Browser integration", () => {
  it("shows while no extension is connected or it's outdated", () => {
    expect(needsRepair(null)).toBe(true);
    expect(needsRepair(status([row("chrome")], { extensionConnected: false }))).toBe(true);
    expect(needsRepair(status([row("chrome")], { extensionOutdated: true }))).toBe(true);
  });

  it("shows for a browser that needs repair while another one is connected", () => {
    expect(needsRepair(status([row("brave"), row("zen", { registered: false, pointsToThisHost: false })]))).toBe(true);
    expect(needsRepair(status([row("brave"), row("firefox", { pointsToThisHost: false })]))).toBe(true);
  });

  it("stays hidden when every installed browser is ready", () => {
    expect(needsRepair(status([row("chrome"), row("helium", { installed: false, registered: false, pointsToThisHost: false })]))).toBe(false);
    // A Flatpak browser can't be repaired from here.
    expect(needsRepair(status([row("chrome"), row("firefox", { supported: false, registered: false, pointsToThisHost: false })]))).toBe(false);
  });
});

describe("Last contact from the extension (#291)", () => {
  it("says how long ago, then the date", () => {
    setLanguage("en");
    const now = Date.UTC(2026, 11, 7, 12, 0, 0);
    expect(formatAgo(now - 20_000, now)).toBe("just now");
    expect(formatAgo(now + 5_000, now)).toBe("just now");
    expect(formatAgo(now - 60_000, now)).toBe("1 min ago");
    expect(formatAgo(now - 59 * 60_000, now)).toBe("59 min ago");
    expect(formatAgo(now - 2 * 3600_000, now)).toBe(formatDate(now - 2 * 3600_000));
  });
});

describe("resolveBrowserConnectState", () => {
  it("hides the spinner in Settings when a development extension is connected and up to date", () => {
    const st = status([row("brave", { supported: false, sandbox: "snap" })], {
      extensionInstallType: "development",
      extensionVersion: "1.4.2",
      extensionOutdated: false,
      connectedBrowsers: [cb("brave", { installType: "development", version: "1.4.2", transport: "bridge" })],
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toEqual({
      connected: true,
      installType: "development",
      outdated: false,
      showRemoveManual: true,
      waitingForStore: false,
      statusKind: "hidden",
    });
  });

  it("shows Connected! in Onboarding when a development extension is connected and up to date", () => {
    const st = status([row("brave", { supported: false, sandbox: "snap" })], {
      extensionInstallType: "development",
      extensionVersion: "1.4.2",
      extensionOutdated: false,
      connectedBrowsers: [cb("brave", { installType: "development", version: "1.4.2", transport: "bridge" })],
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false }),
    ).toEqual({
      connected: true,
      installType: "development",
      outdated: false,
      showRemoveManual: true,
      waitingForStore: false,
      statusKind: "connected",
    });
  });

  it("waits for the store version when a development extension is outdated, and clears when byHand, updated, or store", () => {
    const outdated = status([row("brave")], {
      connectedBrowsers: [cb("brave", { installType: "development", version: "1.4.1" })],
    });
    expect(
      resolveBrowserConnectState({ status: outdated, browser: "brave", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toEqual({
      connected: true,
      installType: "development",
      outdated: true,
      showRemoveManual: true,
      waitingForStore: true,
      statusKind: "waiting-store",
    });
    expect(
      resolveBrowserConnectState({ status: outdated, browser: "brave", connectedFallback: true, byHand: true, hideOwnStatus: true }),
    ).toMatchObject({
      showRemoveManual: false,
      waitingForStore: false,
      statusKind: "hidden",
    });
    expect(
      resolveBrowserConnectState({ status: outdated, browser: "brave", connectedFallback: true, byHand: true }),
    ).toMatchObject({
      statusKind: "connected",
    });

    const updated = status([row("brave")], {
      connectedBrowsers: [cb("brave", { installType: "development", version: "1.4.2" })],
    });
    expect(
      resolveBrowserConnectState({ status: updated, browser: "brave", connectedFallback: true, byHand: false }),
    ).toMatchObject({
      outdated: false,
      waitingForStore: false,
      statusKind: "connected",
    });

    const store = status([row("brave")], {
      connectedBrowsers: [cb("brave", { installType: "normal", version: "1.4.1" })],
    });
    expect(
      resolveBrowserConnectState({ status: store, browser: "brave", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toEqual({
      connected: true,
      installType: "normal",
      outdated: false,
      showRemoveManual: false,
      waitingForStore: false,
      statusKind: "hidden",
    });
  });

  it("waits for the store version when requireStore is set with a development extension", () => {
    const st = status([row("brave")], {
      connectedBrowsers: [cb("brave", { installType: "development", version: "1.4.2" })],
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false, requireStore: true }),
    ).toEqual({
      connected: true,
      installType: "development",
      outdated: false,
      showRemoveManual: true,
      waitingForStore: true,
      statusKind: "waiting-store",
    });
  });

  it("isolates per-browser state when another browser runs a development extension", () => {
    const st = status([row("brave"), row("firefox")], {
      extensionInstallType: "development",
      extensionOutdated: true,
      connectedBrowsers: [
        cb("firefox", { installType: "development", version: "1.4.1" }),
        cb("brave", { installType: "normal", version: "1.4.2", transport: "bridge" }),
      ],
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toEqual({
      connected: true,
      installType: "normal",
      outdated: false,
      showRemoveManual: false,
      waitingForStore: false,
      statusKind: "hidden",
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false }),
    ).toMatchObject({
      showRemoveManual: false,
      statusKind: "connected",
    });
  });

  it("treats an unconnected selected browser as waiting even when another browser is connected", () => {
    const st = status([row("brave"), row("firefox")], {
      extensionConnected: true,
      extensionInstallType: "development",
      connectedBrowsers: [cb("firefox", { installType: "development", version: "1.4.2" })],
    });
    expect(
      resolveBrowserConnectState({ status: st, browser: "brave", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toEqual({
      connected: false,
      installType: null,
      outdated: false,
      showRemoveManual: false,
      waitingForStore: false,
      statusKind: "waiting",
    });
  });

  it("matches browser-family aliases for Zen/Waterfox and Helium/Thorium", () => {
    const st = status([row("zen"), row("helium")], {
      connectedBrowsers: [
        cb("firefox", { installType: "development", version: "1.4.2" }),
        cb("chromium", { installType: "normal", version: "1.4.2" }),
      ],
    });
    expect(findConnectedBrowser(st, "zen")?.browser).toBe("firefox");
    expect(findConnectedBrowser(st, "waterfox")?.browser).toBe("firefox");
    expect(findConnectedBrowser(st, "helium")?.browser).toBe("chromium");
    expect(findConnectedBrowser(st, "thorium")?.browser).toBe("chromium");
    expect(
      resolveBrowserConnectState({ status: st, browser: "zen", connectedFallback: true, byHand: false }),
    ).toMatchObject({ connected: true, showRemoveManual: false, statusKind: "connected" });
    expect(
      resolveBrowserConnectState({ status: st, browser: "helium", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toMatchObject({ connected: true, installType: "normal", statusKind: "hidden" });
  });

  it("hides the status spinner before initial status loads when hideOwnStatus is true", () => {
    expect(
      resolveBrowserConnectState({ status: null, browser: "chrome", connectedFallback: false, byHand: false, hideOwnStatus: true }),
    ).toMatchObject({ connected: false, statusKind: "hidden" });
  });

  it("falls back to legacy global fields when connectedBrowsers is absent and ignores stale installType when disconnected", () => {
    const disconnected = status([row("chrome")], {
      extensionConnected: false,
      extensionInstallType: "development",
      extensionOutdated: true,
    });
    expect(
      resolveBrowserConnectState({ status: disconnected, browser: "chrome", connectedFallback: false, byHand: false }),
    ).toEqual({
      connected: false,
      installType: null,
      outdated: false,
      showRemoveManual: false,
      waitingForStore: false,
      statusKind: "waiting",
    });

    const connectedDev = status([row("chrome")], {
      extensionConnected: true,
      extensionInstallType: "development",
      extensionOutdated: false,
    });
    expect(
      resolveBrowserConnectState({ status: connectedDev, browser: "chrome", connectedFallback: true, byHand: false, hideOwnStatus: true }),
    ).toMatchObject({
      connected: true,
      installType: "development",
      showRemoveManual: true,
      waitingForStore: false,
      statusKind: "hidden",
    });
  });
});

describe("hasStoreExtension", () => {
  it("stays true when any connected browser runs the store build", () => {
    const st = status([row("brave"), row("firefox")], {
      extensionInstallType: "development",
      connectedBrowsers: [
        cb("brave", { connected: true, installType: "normal" }),
        cb("firefox", { connected: true, installType: "development" }),
      ],
    });
    expect(hasStoreExtension(st, true)).toBe(true);
    const offline = status([row("brave")], {
      extensionInstallType: "normal",
      connectedBrowsers: [cb("brave", { connected: false, installType: "normal" })],
    });
    expect(hasStoreExtension(offline, true)).toBe(false);
  });

  it("falls back to global fields when connectedBrowsers is omitted", () => {
    expect(hasStoreExtension(status([row("chrome")], { extensionInstallType: "normal" }), true)).toBe(true);
    expect(hasStoreExtension(status([row("chrome")], { extensionInstallType: "development" }), true)).toBe(false);
    expect(hasStoreExtension(status([row("chrome")], { extensionInstallType: "normal" }), false)).toBe(false);
  });
});
