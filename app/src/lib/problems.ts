// What goes wrong in a window's page is written to Prism's log, so that the diagnostics people
// attach to a report say it: an empty window (#566) used to leave no trace at all.

import { api, inTauri } from "./api";

/** Per page; the Rust side has a limit of its own. */
let left = 10;

/** An error as text: its message and where it came from, without the addresses people download
 *  from (the diagnostics get attached to public reports). */
export function describeProblem(error: unknown): string {
  const text =
    error instanceof Error
      ? error.stack?.includes(error.message)
        ? error.stack
        : `${error.name}: ${error.message}\n${error.stack ?? ""}`
      : typeof error === "string"
        ? error
        : (JSON.stringify(error) ?? String(error));
  return text
    .replace(/\b(https?|ftps?):\/\/([^\s/"'<>)?#]+)[^\s"'<>)]*/gi, (all, scheme: string, host: string) =>
      host === globalThis.location?.host ? all.replace(`${scheme}://${host}`, "") : `${scheme}://${host.replace(/^.*@/, "")}/…`,
    )
    .replace(/\bmagnet:[^\s"'<>)]*/gi, "magnet:…")
    .trim();
}

export function reportProblem(what: string, error?: unknown): void {
  if (!inTauri || left <= 0) return;
  left--;
  const text = error === undefined ? what : `${what}: ${describeProblem(error)}`;
  api.uiProblem(text).catch(() => {});
}

/** Errors nothing in the page handled. */
export function watchProblems(): void {
  window.addEventListener("error", (e) => {
    // Chromium's notice that a layout took two rounds; nothing is wrong.
    if (/^ResizeObserver loop/.test(e.message ?? "")) return;
    reportProblem("page error", e.error ?? e.message);
  });
  window.addEventListener("unhandledrejection", (e) => reportProblem("page error (promise)", e.reason));
}

/** One line per main window: that its page runs, and whether it is drawn. A page that is ready
 *  but never drawn while it is in front points at the graphics driver. */
export function reportStart(): void {
  if (!inTauri) return;
  const ready = Math.round(performance.now());
  let drawn = false;
  requestAnimationFrame(() =>
    requestAnimationFrame(() => {
      drawn = true;
      api.uiReady(ready, Math.round(performance.now())).catch(() => {});
    }),
  );
  window.setTimeout(() => {
    if (!drawn && document.visibilityState === "visible" && document.hasFocus()) {
      reportProblem(`the page was ready after ${ready} ms, but the window isn't drawn after 10 s`);
    }
  }, 10_000);
}
