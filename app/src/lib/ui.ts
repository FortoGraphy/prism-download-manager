// UI-only state (open sheets/dialogs, context menu, toasts, layout preferences).
// Domain state lives in store.ts; this never talks to the backend.

import { create } from "zustand";
import { type ColumnFilters, hasColumnFilters, sanitizeColumnFilters } from "./columnFilters";
import type { ColumnKey } from "./columns";
import { t } from "./i18n";
import type { Category, ColumnFilterPersistence } from "./types";

export type Sheet =
  | { kind: "settings"; section?: string }
  | { kind: "scheduler"; queueId?: string }
  | { kind: "grabber"; projectId?: string | null }
  | { kind: "whatsnew" }
  | { kind: "guide" }
  | { kind: "announcement"; announcement: import("./announcements").Announcement };

export type Dialog =
  | { kind: "category"; category?: Category }
  | { kind: "properties"; id: string }
  | { kind: "delete"; ids: string[]; trash: boolean; withFiles?: boolean }
  | { kind: "batch" }
  | { kind: "speedLimit"; ids: string[] }
  | { kind: "refreshUrl"; id: string }
  | { kind: "redownload"; ids: string[] }
  | { kind: "archivePassword"; id: string };

export type MenuEntry =
  | {
      label: string;
      icon?: import("../design/icons/names").IconName;
      kbd?: string;
      danger?: boolean;
      disabled?: boolean;
      checked?: boolean;
      onSelect?: () => void;
      submenu?: MenuEntry[];
    }
  | { separator: true }
  | { heading: string };

export interface MenuState {
  entries: MenuEntry[];
  x: number;
  y: number;
  /** Anchor rect height so menus opened from buttons drop below them. */
  minWidth?: number;
}

export type ToastKind = "info" | "success" | "error";
export interface Toast {
  id: number;
  kind: ToastKind;
  title: string;
  body?: string;
  action?: { label: string; run: () => void };
}

const LS = "prism.ui";
const LS_FILTERS = "prism.columnFilters";

function loadColumnFilters(): ColumnFilters {
  try {
    return sanitizeColumnFilters(JSON.parse(localStorage.getItem(LS_FILTERS) ?? "{}"));
  } catch {
    return {};
  }
}

function saveColumnFilters(filters: ColumnFilters) {
  try {
    if (hasColumnFilters(filters)) localStorage.setItem(LS_FILTERS, JSON.stringify(filters));
    else localStorage.removeItem(LS_FILTERS);
  } catch {
    /* storage unavailable (private mode / preview) */
  }
}

function removeStoredColumnFilters() {
  try {
    localStorage.removeItem(LS_FILTERS);
  } catch {
    /* storage unavailable (private mode / preview) */
  }
}

interface Persisted {
  bottomOpen: boolean;
  bottomTab: "connections" | "speed" | "info";
  bottomHeight: number;
  /** The sidebar as a narrow icon rail (#239). */
  sidebarCollapsed: boolean;
  widths: Partial<Record<ColumnKey, number>>;
}

function load(): Persisted {
  const fallback: Persisted = { bottomOpen: true, bottomTab: "connections", bottomHeight: 248, sidebarCollapsed: false, widths: {} };
  try {
    return { ...fallback, ...JSON.parse(localStorage.getItem(LS) ?? "{}") };
  } catch {
    return fallback;
  }
}

function save(p: Persisted) {
  try {
    localStorage.setItem(LS, JSON.stringify(p));
  } catch {
    /* storage unavailable (private mode / preview) */
  }
}

/** `missing`: finished downloads whose file is gone (#225), shown only while there are some. */
export type StatusFilter = "all" | "active" | "queued" | "completed" | "failed" | "missing";

interface UiState extends Persisted {
  filter: StatusFilter;
  setFilter: (f: StatusFilter) => void;
  columnFilters: ColumnFilters;
  setColumnFilter: <K extends keyof ColumnFilters>(key: K, value: ColumnFilters[K]) => void;
  clearColumnFilter: (key: ColumnKey) => void;
  clearColumnFilters: () => void;
  syncColumnFilterPersistence: (enabled: boolean, persistence: ColumnFilterPersistence) => void;
  sheet: Sheet | null;
  dialog: Dialog | null;
  menu: (MenuState & { id: number }) | null;
  toasts: Toast[];
  searchFocus: number;
  dragOver: boolean;

  openSheet: (s: Sheet) => void;
  closeSheet: () => void;
  openDialog: (d: Dialog) => void;
  closeDialog: () => void;
  openMenu: (m: MenuState) => void;
  closeMenu: () => void;
  focusSearch: () => void;
  setBottom: (p: Partial<Pick<Persisted, "bottomOpen" | "bottomTab" | "bottomHeight">>) => void;
  setSidebarCollapsed: (v: boolean) => void;
  setWidths: (widths: Partial<Record<ColumnKey, number>>) => void;
  setDragOver: (v: boolean) => void;
  dismissToast: (id: number) => void;
}

const persisted = (s: UiState): Persisted => ({ bottomOpen: s.bottomOpen, bottomTab: s.bottomTab, bottomHeight: s.bottomHeight, sidebarCollapsed: s.sidebarCollapsed, widths: s.widths });
let nextMenuId = 0;
let filterPersistence: ColumnFilterPersistence = "session";
let filtersEnabled = true;
let filtersHydrated = false;

export const useUi = create<UiState>((set, get) => ({
  ...load(),
  filter: "all",
  setFilter: (filter) => set({ filter }),
  columnFilters: {},
  setColumnFilter: (key, value) => {
    const next: ColumnFilters = { ...get().columnFilters };
    if (value === undefined) delete next[key];
    else next[key] = value;
    const clean = sanitizeColumnFilters(next);
    set({ columnFilters: clean });
    if (filtersEnabled && filterPersistence === "remember") saveColumnFilters(clean);
  },
  clearColumnFilter: (key) => {
    const next: ColumnFilters = { ...get().columnFilters };
    delete next[key];
    set({ columnFilters: next });
    if (filtersEnabled && filterPersistence === "remember") saveColumnFilters(next);
  },
  clearColumnFilters: () => {
    if (!hasColumnFilters(get().columnFilters)) {
      if (filterPersistence === "remember") removeStoredColumnFilters();
      return;
    }
    set({ columnFilters: {} });
    if (filterPersistence === "remember") removeStoredColumnFilters();
  },
  syncColumnFilterPersistence: (enabled, persistence) => {
    filtersEnabled = enabled;
    filterPersistence = persistence;
    if (!enabled) {
      filtersHydrated = true;
      removeStoredColumnFilters();
      if (hasColumnFilters(get().columnFilters)) set({ columnFilters: {} });
      return;
    }
    if (persistence === "remember") {
      if (!filtersHydrated) {
        filtersHydrated = true;
        const stored = loadColumnFilters();
        if (hasColumnFilters(stored) && !hasColumnFilters(get().columnFilters)) set({ columnFilters: stored });
      } else {
        saveColumnFilters(get().columnFilters);
      }
    } else {
      filtersHydrated = true;
      removeStoredColumnFilters();
    }
  },
  sheet: null,
  dialog: null,
  menu: null,
  toasts: [],
  searchFocus: 0,
  dragOver: false,

  openSheet: (sheet) => set({ sheet, menu: null }),
  closeSheet: () => set({ sheet: null, menu: null }),
  openDialog: (dialog) => set({ dialog, menu: null }),
  closeDialog: () => set({ dialog: null, menu: null }),
  openMenu: (menu) => set({ menu: { ...menu, id: ++nextMenuId } }),
  closeMenu: () => set({ menu: null }),
  focusSearch: () => set({ searchFocus: get().searchFocus + 1 }),
  setBottom: (p) => {
    set(p);
    save(persisted(get()));
  },
  setSidebarCollapsed: (sidebarCollapsed) => {
    set({ sidebarCollapsed });
    save(persisted(get()));
  },
  setWidths: (widths) => {
    set({ widths: { ...get().widths, ...widths } });
    save(persisted(get()));
  },
  setDragOver: (dragOver) => set({ dragOver }),
  dismissToast: (id) => set({ toasts: get().toasts.filter((x) => x.id !== id) }),
}));

let toastSeq = 0;

export function toast(title: string, opts: { kind?: ToastKind; body?: string; action?: Toast["action"]; ms?: number } = {}) {
  const id = ++toastSeq;
  const entry: Toast = { id, kind: opts.kind ?? "info", title, body: opts.body, action: opts.action };
  // The same message again replaces the one still showing instead of stacking a copy
  // (clicking "Install / repair tools" three times showed "Video tools ready" three times).
  // Toasts with an action (Undo…) each act on their own item, so they all stay.
  const same = (x: Toast) => !x.action && !entry.action && x.kind === entry.kind && x.title === title && x.body === entry.body;
  useUi.setState((s) => ({ toasts: [...s.toasts.filter((x) => !same(x)).slice(-3), entry] }));
  const ms = opts.ms ?? (entry.kind === "error" ? 8000 : 4500);
  setTimeout(() => useUi.getState().dismissToast(id), ms);
  return id;
}

/** Run a backend call; failures become an error toast instead of an unhandled rejection. */
export async function attempt<T>(p: Promise<T>, failTitle = t("Something went wrong")): Promise<T | undefined> {
  try {
    return await p;
  } catch (e) {
    toast(failTitle, { kind: "error", body: e instanceof Error ? e.message : String(e) });
    return undefined;
  }
}
