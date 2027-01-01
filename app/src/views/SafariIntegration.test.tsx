import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api, type IntegrationStatus } from "../lib/api";
import * as ui from "../lib/ui";
import { BrowserConnect } from "./BrowserConnect";
import { openSafariSettings } from "./SafariIntegration";
import { IntegrationList } from "./sheets/SettingsSheet";

vi.hoisted(() => {
  vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Macintosh)" });
  vi.stubGlobal("location", { search: "" });
});

const status = (over: Partial<IntegrationStatus>): IntegrationStatus => ({
  hostExists: true,
  browsers: [{ browser: "edge", name: "Microsoft Edge", installed: true, registered: true, pointsToThisHost: true }],
  ...over,
});

const rows = (s: IntegrationStatus) => renderToStaticMarkup(<IntegrationList status={s} />);
const guide = (s: IntegrationStatus) => renderToStaticMarkup(<BrowserConnect status={s} connected={!!s.extensionConnected} />);

describe("Prism for Safari", () => {
  afterEach(() => vi.restoreAllMocks());

  it("puts Safari first and reads its enabled state even without recent browser contact", () => {
    const html = rows(status({ safari: "enabled", extensionConnected: false }));
    expect(html).toContain("Prism for Safari is enabled");
    expect(html.indexOf("Safari")).toBeLessThan(html.indexOf("Microsoft Edge"));
    expect(html.slice(0, html.indexOf("Microsoft Edge"))).toContain("Ready");
    expect(html).toContain("Safari Settings");
  });

  it.each([
    ["disabled", "Turn on Prism for Safari", "Off"],
    ["unknown", "Check the extension in Safari", "Unknown"],
  ] as const)("keeps Safari %s when another browser connects", (safari, note, badge) => {
    const html = rows(status({ safari, extensionConnected: true, lastSeen: Date.now() }));
    const first = html.slice(0, html.indexOf("Microsoft Edge"));
    expect(first).toContain(note);
    expect(first).toContain(badge);
    expect(first).not.toContain("Ready");
  });

  it("reports a missing native host even if Safari is enabled", () => {
    const s = status({ safari: "enabled", hostExists: false });
    expect(rows(s)).toContain("Reinstall Prism to restore its browser helper.");
    expect(guide(s)).not.toContain("Safari Settings");
  });

  it("offers the native Safari guide without a store or unpacked install", () => {
    const html = guide(status({ safari: "enabled", extensionConnected: true, extensionInstallType: "development" }));
    expect(html.indexOf("Safari")).toBeLessThan(html.indexOf("Edge"));
    expect(html).toContain("Safari → Settings → Extensions");
    expect(html).toContain("Download with Prism");
    expect(html).toContain("Capture file links");
    expect(html).not.toMatch(/Chrome Web Store|by hand|Connected!|Waiting for the extension/);
  });

  it.each([null, undefined])("leaves the store guide intact if Safari is absent (%s)", (safari) => {
    const s = status({ safari });
    expect(rows(s)).not.toContain("Safari");
    expect(guide(s)).not.toContain("Safari");
    expect(guide(s)).toContain("Open Prism in the Chrome Web Store");
  });

  it("opens Safari settings and explains the manual route on failure", async () => {
    const open = vi.spyOn(api, "openSafariSettings").mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("unavailable"));
    const toast = vi.spyOn(ui, "toast").mockReturnValue(1);
    await openSafariSettings();
    expect(open).toHaveBeenCalledOnce();
    expect(toast).not.toHaveBeenCalled();
    await openSafariSettings();
    expect(toast).toHaveBeenCalledWith("Couldn't open Safari settings", expect.objectContaining({ body: "Safari → Settings → Extensions" }));
  });
});
