import type { ComponentProps, MouseEvent, ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "../lib/mock";
import { useApp } from "../lib/store";
import type { Bootstrap, SecondaryDownloadAction, StartMode } from "../lib/types";
import type { MenuEntry } from "../lib/ui";
import BatchWindow from "../windows/BatchWindow";
import CaptureWindow from "../windows/CaptureWindow";
import ModelWindow from "../windows/ModelWindow";
import TorrentWindow from "../windows/TorrentWindow";
import VideoWindow from "../windows/VideoWindow";
import { openMenuAt } from "./MenuHost";
import { SecondaryDownloadButton } from "./SecondaryDownloadButton";

vi.hoisted(() => vi.stubGlobal("location", { search: "" }));
vi.mock("./MenuHost", { spy: true });
vi.mock("../lib/store", async (importOriginal) => {
  const original = await importOriginal<typeof import("../lib/store")>();
  return {
    ...original,
    useApp: Object.assign(
      (select: (state: ReturnType<typeof original.useApp.getState>) => unknown) => select(original.useApp.getState()),
      original.useApp,
    ),
  };
});

const onStart = vi.fn<(mode: StartMode) => void>();
const anchor = {} as HTMLElement;
let boot: Bootstrap;

beforeEach(async () => {
  boot = structuredClone(await invoke<Bootstrap>("bootstrap"));
  const main = boot.queues[0];
  boot.queues = [main, { ...main, id: "night-id", name: "Night downloads", running: false }];
  useApp.setState({ settings: boot.settings, queues: boot.queues });
  onStart.mockClear();
  vi.mocked(openMenuAt).mockReset().mockImplementation(() => {});
});

function setPreference(preference: SecondaryDownloadAction) {
  useApp.setState({ settings: { ...boot.settings, downloads: { ...boot.settings.downloads, secondaryAction: preference } } });
}

function buttons(props: Partial<ComponentProps<typeof SecondaryDownloadButton>> = {}) {
  const split = SecondaryDownloadButton({ disabled: false, onStart, ...props });
  return split.props.children as ReactElement<ComponentProps<"button">>[];
}

function click(button: ReactElement<ComponentProps<"button">>) {
  button.props.onClick?.({ currentTarget: anchor } as MouseEvent<HTMLButtonElement>);
}

function select(entry: MenuEntry) {
  if (!("label" in entry)) throw new Error("Expected a menu item");
  entry.onSelect?.();
}

describe("secondary download actions", () => {
  it("keeps Download later as the default and retains the model's Start all now", () => {
    const [primary, arrow] = buttons({ startAllNow: true });
    expect(primary.props.title).toBe("Download later");
    click(primary);
    expect(onStart).toHaveBeenLastCalledWith({ type: "later" });
    click(arrow);
    const [now, later] = vi.mocked(openMenuAt).mock.calls[0][1];
    select(now);
    expect(onStart).toHaveBeenLastCalledWith({ type: "now" });
    select(later);
    expect(onStart).toHaveBeenLastCalledWith({ type: "later" });
  });

  it.each([["main", "Main queue"], ["night-id", "Night downloads"]])("adds directly to %s by ID", (queueId, queueName) => {
    setPreference({ type: "queue", queueId });
    const [button] = buttons();
    expect(button.props.title).toBe(`Add to ${queueName}`);
    click(button);
    expect(onStart).toHaveBeenCalledExactlyOnceWith({ type: "queue", queueId });
    expect(openMenuAt).not.toHaveBeenCalled();
  });

  it("opens the queue picker directly and submits only after a selection", () => {
    setPreference({ type: "queuePicker" });
    const [button] = buttons();
    expect(button.props.title).toBe("Add to queue");
    click(button);
    expect(onStart).not.toHaveBeenCalled();
    const [heading, main, custom] = vi.mocked(openMenuAt).mock.calls[0][1];
    expect(heading).toEqual({ heading: "Add to queue" });
    expect(main).toMatchObject({ label: "Main queue", icon: "start-queue" });
    expect(custom).toMatchObject({ label: "Night downloads", icon: "queue" });
    select(custom);
    expect(onStart).toHaveBeenCalledExactlyOnceWith({ type: "queue", queueId: "night-id" });
  });

  it("refreshes a picker selection if that queue was replaced with one having the same name", () => {
    setPreference({ type: "queuePicker" });
    click(buttons()[0]);
    const oldQueue = vi.mocked(openMenuAt).mock.calls[0][1][2];
    useApp.setState({ queues: [boot.queues[0], { ...boot.queues[1], id: "replacement" }] });
    select(oldQueue);
    expect(onStart).not.toHaveBeenCalled();
    select(vi.mocked(openMenuAt).mock.calls[1][1][2]);
    expect(onStart).toHaveBeenCalledExactlyOnceWith({ type: "queue", queueId: "replacement" });
  });

  it("falls back when the preferred queue disappears, even between render and click", () => {
    setPreference({ type: "queue", queueId: "night-id" });
    const [button] = buttons();
    useApp.setState({ queues: [boot.queues[0]] });
    expect(buttons()[0].props.title).toBe("Add to queue");
    click(button);
    expect(vi.mocked(openMenuAt).mock.calls[0][1]).toHaveLength(2);
    expect(onStart).not.toHaveBeenCalled();
    useApp.setState({ queues: [] });
    expect(buttons()[0].props.title).toBe("Download later");
    click(button);
    expect(onStart).toHaveBeenCalledExactlyOnceWith({ type: "later" });
  });

  it.each([
    ["file", <CaptureWindow id="test" />, true],
    ["video", <VideoWindow id="test" />, false],
    ["batch", <BatchWindow id="test" />, true],
    ["torrent", <TorrentWindow source="test" />, true],
    ["model", <ModelWindow source="test" />, true],
  ])("renders the configured action and arrow in the %s dialog", (_, dialog, disabled) => {
    setPreference({ type: "queue", queueId: "night-id" });
    const html = renderToStaticMarkup(dialog);
    expect(html).toContain(`class="btn"${disabled ? ' disabled=""' : ""} title="Add to Night downloads"`);
    expect(html).toContain('aria-label="More start options"');
    expect(html).toContain('class="btn btn--primary"');
  });
});
