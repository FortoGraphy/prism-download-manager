import { beforeEach, describe, expect, it, vi } from "vitest";

const text = vi.hoisted(() => ({ value: "" }));
vi.mock("./win", async (original) => ({ ...(await original<typeof import("./win")>()), readClipboardText: async () => text.value }));

import { actions } from "./actions";
import { api } from "./api";

describe("Ctrl+V in the list", () => {
  const batch = vi.spyOn(api, "batchFromText").mockResolvedValue(undefined as never);
  const add = vi.spyOn(actions, "openAddUrl").mockImplementation(() => {});
  beforeEach(() => {
    batch.mockClear();
    add.mockClear();
  });

  it("opens Add URL for one link", async () => {
    text.value = " https://example.org/a.zip\n";
    await actions.pasteLinks();
    expect(add).toHaveBeenCalledOnce();
    expect(batch).not.toHaveBeenCalled();
  });

  it("opens a list for several, without the text around them", async () => {
    text.value = "First https://example.org/a.zip and\nhttps://example.org/b.zip";
    await actions.pasteLinks();
    expect(batch).toHaveBeenCalledWith("https://example.org/a.zip\nhttps://example.org/b.zip");
    expect(add).not.toHaveBeenCalled();
  });

  it("does nothing with other text", async () => {
    text.value = "Hello there";
    await actions.pasteLinks();
    expect(batch).not.toHaveBeenCalled();
    expect(add).not.toHaveBeenCalled();
  });
});
