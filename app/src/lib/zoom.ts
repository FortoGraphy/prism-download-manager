// Interface size (#86): Settings › Appearance zooms every window's page, as Ctrl+plus does in a
// browser, apart from the system's display scaling. The core zooms the windows and opens the
// dialogs bigger by as much; a page sets it again when it starts, in case its webview lost it.

import { inTauri } from "./api";
import type { Settings } from "./types";

/** The sizes offered, in percent. */
export const UI_SCALES = [80, 90, 100, 110, 125, 150, 175, 200] as const;

/** The pages' zoom as a factor: `uiScale` kept to 80–200 %, as the core does. */
export function uiZoom(s: Settings | null | undefined): number {
  const pct = s?.appearance.uiScale ?? 100;
  return Math.min(200, Math.max(80, Number.isFinite(pct) ? pct : 100)) / 100;
}

/** How much bigger this window is than its content at 100 %: Prism's own zoom and, on Windows,
 *  the system's "Text size" (`text_scale` in windows.rs), which the page is shown at too. */
export function windowScale(s: Settings | null | undefined): number {
  const text = (globalThis as { __PRISM_TEXT_SCALE__?: unknown }).__PRISM_TEXT_SCALE__;
  return uiZoom(s) * (typeof text === "number" && text >= 1 && text <= 2.25 ? text : 1);
}

/** The size one step up (Ctrl+plus) or down (Ctrl+minus) from `pct`; 0 goes back to 100 %. */
export function stepScale(pct: number, dir: 1 | -1 | 0): number {
  if (dir === 0) return 100;
  if (dir > 0) return UI_SCALES.find((x) => x > pct) ?? UI_SCALES[UI_SCALES.length - 1];
  return [...UI_SCALES].reverse().find((x) => x < pct) ?? UI_SCALES[0];
}

let applied = 1;

/** Zooms this window's page, when it isn't at that zoom already. */
export function applyZoom(zoom: number) {
  if (!inTauri || Math.abs(zoom - applied) < 1e-6) return;
  applied = zoom;
  void import("@tauri-apps/api/webview")
    .then(({ getCurrentWebview }) => getCurrentWebview().setZoom(zoom))
    .catch(() => undefined);
}
