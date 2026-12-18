// A window that can't be seen draws nothing (#396). Hidden (in the tray) the web view already
// stops; minimized, it kept drawing every frame of its animations, with a GPU busy for a window
// nobody saw. While this window is minimized or hidden, `<html class="is-asleep">` pauses every
// animation and transition, and `useThrottledStore` values and download details wait until it's back.

import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { inTauri } from "./api";

let asleep = false;
let started = false;
const listeners = new Set<() => void>();

/** Exported for tests; the window's own state comes from `watchAsleep`. */
export function setAsleep(value: boolean) {
  if (value === asleep) return;
  asleep = value;
  if (typeof document !== "undefined") document.documentElement.classList.toggle("is-asleep", value);
  for (const l of listeners) l();
}

/** Whether this window is minimized or hidden now. */
export function isAsleep(): boolean {
  return asleep;
}

/** Calls `fn` when the window falls asleep or wakes up; returns the unsubscribe. */
export function onAsleepChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function useAsleep(): boolean {
  return useSyncExternalStore(onAsleepChange, isAsleep, () => false);
}

/** How often a sleeping window checks it is still minimized: a missed restore can't leave it
 *  frozen for longer. */
const RECHECK_MS = 2000;

/** Starts watching this window (once, from `App`). */
export function watchAsleep() {
  if (started || typeof document === "undefined") return;
  started = true;
  let hidden = document.visibilityState === "hidden";
  let minimized = false;
  const update = () => setAsleep(hidden || minimized);
  document.addEventListener("visibilitychange", () => {
    hidden = document.visibilityState === "hidden";
    update();
  });
  update();
  if (!inTauri) return;
  void (async () => {
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const w = getCurrentWindow();
    let timer: number | undefined;
    const check = async () => {
      window.clearTimeout(timer);
      minimized = await w.isMinimized().catch(() => false);
      update();
      if (minimized) timer = window.setTimeout(() => void check(), RECHECK_MS);
    };
    // Minimizing resizes the window and takes its focus; restoring gives both back.
    await w.onResized(() => void check());
    await w.onFocusChanged(() => void check());
    await check();
  })().catch((e) => console.warn("asleep: could not watch the window", e));
}

/** A zustand store, as far as `useThrottledStore` needs one. */
interface Store<S> {
  getState(): S;
  subscribe(listener: () => void): () => void;
}

/**
 * `select(store)`, changed at most once every `ms` (the latest value when the time is up) and not
 * while the window is asleep. A download's window gets its progress four times a second; showing
 * it twice is plenty, and every change shown is a frame drawn. The component doesn't even render
 * in between: the store is watched here, not through a hook that renders on every change.
 */
export function useThrottledStore<S, T>(store: Store<S>, select: (s: S) => T, ms: number): T {
  const selectRef = useRef(select);
  selectRef.current = select;
  const [shown, setShown] = useState(() => select(store.getState()));
  const sleeping = useAsleep();
  useEffect(() => {
    if (sleeping) return;
    let last = 0;
    let timer: number | undefined;
    const show = () => {
      timer = undefined;
      last = Date.now();
      const value = selectRef.current(store.getState());
      setShown((prev) => (Object.is(prev, value) ? prev : value));
    };
    const changed = () => {
      if (timer !== undefined || isAsleep()) return;
      const wait = last + ms - Date.now();
      if (wait <= 0) show();
      else timer = window.setTimeout(show, wait);
    };
    // Awake again (or just mounted): show what changed meanwhile.
    changed();
    const off = store.subscribe(changed);
    return () => {
      off();
      window.clearTimeout(timer);
    };
  }, [store, ms, sleeping]);
  return shown;
}
