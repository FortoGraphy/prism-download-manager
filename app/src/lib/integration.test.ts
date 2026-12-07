import { describe, expect, it } from "vitest";
import type { BrowserIntegration, IntegrationStatus } from "./api";
import { formatAgo, formatDate } from "./format";
import { setLanguage } from "./i18n";
import { needsRepair } from "./integration";

const row = (browser: string, over: Partial<BrowserIntegration> = {}): BrowserIntegration => ({
  browser,
  installed: true,
  supported: true,
  registered: true,
  pointsToThisHost: true,
  ...over,
});
const status = (browsers: BrowserIntegration[], over: Partial<IntegrationStatus> = {}): IntegrationStatus => ({
  browsers,
  extensionConnected: true,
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
