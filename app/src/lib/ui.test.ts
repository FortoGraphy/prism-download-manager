import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let storage: Map<string, string>;

async function reloadUi() {
  vi.resetModules();
  return (await import("./ui")).useUi;
}

describe("sidebar layout persistence", () => {
  beforeEach(() => {
    storage = new Map();
    vi.stubGlobal("localStorage", {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => storage.set(key, value),
    });
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.resetModules();
  });

  it("keeps a collapsed sidebar saved by 1.3.2 and defaults its expanded width", async () => {
    storage.set("prism.ui", JSON.stringify({ sidebarCollapsed: true }));

    const ui = await reloadUi();

    expect(ui.getState()).toMatchObject({ sidebarCollapsed: true, sidebarWidth: 228 });
  });

  it("keeps a width saved by the Liquid Glass preview and defaults to expanded", async () => {
    storage.set("prism.ui", JSON.stringify({ sidebarWidth: 320 }));

    const ui = await reloadUi();

    expect(ui.getState()).toMatchObject({ sidebarCollapsed: false, sidebarWidth: 320 });
  });

  it("restores the preferred width through collapse, other layout changes, and expansion", async () => {
    let ui = await reloadUi();
    ui.getState().setSidebarWidth(340);
    ui.getState().setSidebarCollapsed(true);

    ui = await reloadUi();
    expect(ui.getState()).toMatchObject({ sidebarCollapsed: true, sidebarWidth: 340 });

    ui.getState().setBottom({ bottomOpen: false, bottomTab: "info", bottomHeight: 300 });
    ui.getState().setWidths({ speed: 112, eta: 72 });

    ui = await reloadUi();
    expect(ui.getState()).toMatchObject({
      sidebarCollapsed: true,
      sidebarWidth: 340,
      bottomOpen: false,
      bottomTab: "info",
      bottomHeight: 300,
      widths: { speed: 112, eta: 72 },
    });

    ui.getState().setSidebarCollapsed(false);

    ui = await reloadUi();
    expect(ui.getState()).toMatchObject({ sidebarCollapsed: false, sidebarWidth: 340, widths: { speed: 112, eta: 72 } });
  });

  it("keeps paired column widths saved by 1.3.3 through sidebar resizing and reloads", async () => {
    storage.set("prism.ui", JSON.stringify({ widths: { speed: 112, eta: 72, size: 96 }, sidebarCollapsed: true }));

    let ui = await reloadUi();
    ui.getState().setSidebarWidth(320);
    ui.getState().setSidebarCollapsed(false);
    ui.getState().setWidths({ speed: 120, eta: 64 });

    ui = await reloadUi();
    expect(ui.getState()).toMatchObject({
      sidebarCollapsed: false,
      sidebarWidth: 320,
      widths: { speed: 120, eta: 64, size: 96 },
    });
  });
});
