import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { handleEvent, applyAppearance, useApp } from "./store";
import type { DownloadItem, Progress, Settings, Status } from "./types";
import { accentVars } from "./color";

const item = (status: Status): DownloadItem => ({
  id: "a",
  kind: "http",
  url: "https://example.com/file.zip",
  fileName: "file.zip",
  saveDir: "/downloads",
  size: 1000,
  downloaded: 1000,
  status,
  category: "compressed",
  description: "",
  addedAt: 0,
  connections: 8,
  speedLimit: 0,
  trashed: false,
  position: 0,
  mirrors: [],
});
const progress = (downloaded: number): Progress => ({ id: "a", status: "downloading", downloaded, size: 1000, speed: 5000, connections: 8 });

describe("live progress (#41)", () => {
  beforeEach(() => useApp.setState({ items: { a: item("downloading") }, progress: {} }));

  it("progress that arrives after the download finished doesn't bring it back", () => {
    handleEvent({ type: "progress", payload: [progress(900)] });
    expect(useApp.getState().progress.a?.downloaded).toBe(900);
    handleEvent({ type: "itemUpdated", payload: item("completed") });
    expect(useApp.getState().progress.a).toBeUndefined();
    // A late tick: the row must stay completed.
    handleEvent({ type: "progress", payload: [progress(1000)] });
    expect(useApp.getState().progress.a).toBeUndefined();
    expect(useApp.getState().items.a.status).toBe("completed");
  });

  it("a download started again shows its progress", () => {
    handleEvent({ type: "itemUpdated", payload: item("completed") });
    handleEvent({ type: "itemUpdated", payload: item("connecting") });
    handleEvent({ type: "progress", payload: [progress(10)] });
    expect(useApp.getState().progress.a?.downloaded).toBe(10);
  });

  it("the whole list sent again drops the progress of downloads that stopped", () => {
    handleEvent({ type: "progress", payload: [progress(500)] });
    handleEvent({ type: "itemsAdded", payload: [item("completed")] });
    expect(useApp.getState().progress.a).toBeUndefined();
    expect(useApp.getState().items.a.status).toBe("completed");
  });
});

describe("appearance theme application", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("applies Liquid Glass independently of light and dark color modes", () => {
    const customAccent = "#173cbd";
    const vars = new Map<string, string>();
    const root = {
      dataset: {} as DOMStringMap,
      classList: { toggle: vi.fn() },
      style: {
        setProperty: vi.fn((name: string, value: string) => vars.set(name, value)),
        removeProperty: vi.fn((name: string) => vars.delete(name)),
      },
    } as unknown as HTMLElement;
    vi.stubGlobal("document", { documentElement: root });
    vi.stubGlobal("window", { matchMedia: () => ({ matches: false }) });

    const makeSettings = (theme: Settings["appearance"]["theme"], glassStyle: Settings["appearance"]["glassStyle"]): Settings =>
      ({
        appearance: {
          theme,
          glassStyle,
          accent: "custom",
          customAccent,
          density: "comfortable",
          motion: "system",
          reduceTransparency: true,
          windowMaterial: true,
          uiScale: 100,
        },
      }) as Settings;

    applyAppearance(makeSettings("light", "liquid-glass"));
    expect(root.dataset.theme).toBe("light");
    expect(root.dataset.glassStyle).toBe("liquid-glass");
    for (const [name, value] of Object.entries(accentVars(customAccent, "light"))) {
      expect(vars.get(name)).toBe(value);
    }
    expect(root.classList.toggle).toHaveBeenCalledWith("no-blur", true);
    expect(root.classList.toggle).toHaveBeenCalledWith("reduce-motion", false);
    expect(root.classList.toggle).toHaveBeenCalledWith("window-material", true);

    applyAppearance(makeSettings("dark", "liquid-glass"));
    expect(root.dataset.theme).toBe("dark");
    expect(root.dataset.glassStyle).toBe("liquid-glass");

    applyAppearance(makeSettings("dark", "classic"));
    expect(root.dataset.theme).toBe("dark");
    expect(root.dataset.glassStyle).toBe("classic");
  });

  it.each([
    { host: "browser preview", native: false },
    { host: "native app", native: true },
  ])("keeps caption controls appropriate for the $host when system title bar changes", async ({ native }) => {
    const classes = new Set<string>();
    const root = {
      dataset: {} as DOMStringMap,
      classList: {
        toggle: (name: string, enabled: boolean) => enabled ? classes.add(name) : classes.delete(name),
      },
      style: { setProperty: vi.fn(), removeProperty: vi.fn() },
    };
    vi.stubGlobal("document", { documentElement: root });
    vi.stubGlobal("window", {
      ...(native ? { __TAURI_INTERNALS__: {} } : {}),
      matchMedia: () => ({ matches: false }),
    });
    vi.resetModules();
    const { applyAppearance: apply } = await import("./store");
    const settings = {
      appearance: {
        theme: "dark", glassStyle: "liquid-glass", accent: "prism", density: "comfortable",
        motion: "system", reduceTransparency: false, windowMaterial: false, systemTitleBar: true, uiScale: 100,
      },
    } as Settings;

    apply(settings);

    // This class hides the custom caption buttons; only a native window can replace them.
    expect(classes.has("system-frame")).toBe(native);
    expect(root.dataset).toMatchObject({ theme: "dark", glassStyle: "liquid-glass" });

    apply({ ...settings, appearance: { ...settings.appearance, systemTitleBar: false, theme: "light", glassStyle: "classic" } });

    expect(classes.has("system-frame")).toBe(false);
    expect(root.dataset).toMatchObject({ theme: "light", glassStyle: "classic" });
  });
});
