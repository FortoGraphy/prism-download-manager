import type { ReactElement, ReactNode } from "react";
import { expect, it, vi } from "vitest";
import { api } from "../../lib/api";
import { RefreshUrlDialog } from "./Dialogs";

const hooks = vi.hoisted(() => ({
  state: new Map<number, unknown>(),
  cursor: 0,
  effect: undefined as (() => void | (() => void)) | undefined,
}));
vi.mock("react", async (original) => ({
  ...await original<typeof import("react")>(),
  useState: (initial: unknown) => {
    const index = hooks.cursor++;
    return [hooks.state.has(index) ? hooks.state.get(index) : initial, (value: unknown) => hooks.state.set(index, value)];
  },
  useEffect: (effect: () => void | (() => void)) => { hooks.effect = effect; },
}));
vi.mock("../../lib/store", () => ({ useApp: (select: (state: unknown) => unknown) => select({ items: { item: { id: "item", url: "https://example.test/file" } } }) }));
vi.mock("../../lib/api", () => ({
  inTauri: true,
  api: { beginAddressRefresh: vi.fn(async () => "token"), addressRefreshStatus: vi.fn(async () => "waiting"), cancelAddressRefresh: vi.fn(async () => false) },
}));

it("requires the browser button before starting a refresh and cancels on dismissal", async () => {
  const render = () => {
    hooks.cursor = 0;
    return RefreshUrlDialog({ id: "item", onClose: vi.fn() });
  };
  const dialog = render();
  hooks.effect?.();
  expect(api.beginAddressRefresh).not.toHaveBeenCalled();

  const findButton = (element: ReactNode): ReactElement<{ onClick: () => void }> | undefined => {
    const props = (element as ReactElement<{ children?: ReactNode; onClick?: () => void }> | null)?.props;
    if (!props) return undefined;
    if (props.children === "Open in browser" && props.onClick) return element as ReactElement<{ onClick: () => void }>;
    return [props.children].flat().map(findButton).find(Boolean);
  };
  const button = findButton(dialog.props.footer);
  expect(button).toBeDefined();
  button!.props.onClick();
  render();
  const cleanup = hooks.effect?.();
  await vi.waitFor(() => expect(api.addressRefreshStatus).toHaveBeenCalledWith("token"));
  expect(api.beginAddressRefresh).toHaveBeenCalledExactlyOnceWith("item");
  cleanup?.();
  expect(api.cancelAddressRefresh).toHaveBeenCalledWith("token");
});
