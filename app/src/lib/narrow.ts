// Phones (Prism on a server, opened on an iPhone or another small screen): the main window
// changes its layout below this width. The desktop app's windows never get this narrow.

import { useSyncExternalStore } from "react";
import { inServer } from "./server";

/** As the `@media` of styles/server.css: a narrow screen, or a phone held sideways. */
const QUERY = "(max-width: 700px), (max-height: 500px) and (pointer: coarse)";

const media = inServer && typeof window !== "undefined" && window.matchMedia ? window.matchMedia(QUERY) : null;

const subscribe = (cb: () => void) => {
  media?.addEventListener("change", cb);
  return () => media?.removeEventListener("change", cb);
};

/** True on a phone-sized screen (only ever on a server). */
export function useNarrow(): boolean {
  return useSyncExternalStore(subscribe, () => !!media?.matches, () => false);
}
