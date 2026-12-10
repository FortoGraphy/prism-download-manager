import { afterEach, describe, expect, it, vi } from "vitest";
import { demoBackend, type DemoHost } from "./demoHost";

afterEach(() => vi.unstubAllGlobals());

describe("demo download window", () => {
  it("uses the same progress route for manual and automatic window requests", async () => {
    const invoke = vi.fn();
    const host: DemoHost = {
      open: vi.fn(),
      close: vi.fn(),
      backend: { invoke, subscribe: vi.fn(), subscribeApp: vi.fn() } as unknown as NonNullable<DemoHost["backend"]>,
    };
    vi.stubGlobal("window", { parent: { __prismDemoHost: host } });
    const backend = await demoBackend();

    await backend.invoke("open_details", { id: "download-1" });
    await backend.invoke("open_window", { kind: "progress", id: "download-1" });

    expect(host.open).toHaveBeenNthCalledWith(1, "progress/download-1");
    expect(host.open).toHaveBeenNthCalledWith(2, "progress/download-1");
    expect(invoke).not.toHaveBeenCalled();
  });
});
