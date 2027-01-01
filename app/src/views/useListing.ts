import { useMemo } from "react";
import { shallow } from "zustand/vanilla/shallow";
import { t } from "../lib/i18n";
import { displayName, matchesFilter } from "../lib/present";
import { type AppState, type SortKey, useApp, visibleItems } from "../lib/store";
import { type StatusFilter, useUi } from "../lib/ui";

/** Ordered ids for the sidebar view + title-row status filter + search. */
export function listIds(s: AppState, filter: StatusFilter): string[] {
  const list = visibleItems(s);
  if (filter === "missing") return list.filter((i) => isMissing(s, i.id)).map((i) => i.id);
  return (filter === "all" ? list : list.filter((i) => matchesFilter(s.progress[i.id]?.status ?? i.status, filter))).map((i) => i.id);
}

/** A finished download whose file is no longer where it was saved (#225). */
export function isMissing(s: Pick<AppState, "missing" | "items" | "progress">, id: string): boolean {
  const item = s.items[id];
  return !!s.missing[id] && !!item && (s.progress[id]?.status ?? item.status) === "completed";
}

// Sidebar views and these sorts use stored item fields. Every filter except "all" reads live progress.
const STATIC_SORTS: SortKey[] = ["added", "name", "size", "status", "lastTry", "category", "dir"];

export function createListSelector() {
  let cached: Pick<AppState, "items" | "view" | "search" | "sort"> | undefined;
  let ids: string[] = [];
  return (s: AppState, filter: StatusFilter) => {
    const { items, view, search, sort } = s;
    const cacheable = filter === "all" && STATIC_SORTS.includes(sort.key);
    if (cacheable && cached?.items === items && cached.view === view && cached.search === search && cached.sort === sort) return ids;

    const next = listIds(s, filter);
    if (ids.length !== next.length || !shallow(ids, next)) ids = next;
    cached = cacheable ? { items, view, search, sort } : undefined;
    return ids;
  };
}

/** Same as listIds, re-rendering only when the ordered list actually changes. */
export function useVisibleIds(): string[] {
  const filter = useUi((s) => s.filter);
  const select = useMemo(createListSelector, []);
  return useApp((s) => select(s, filter));
}

/** Title for the current sidebar view. */
export function useViewTitle(): string {
  return useApp((s) => {
    const v = s.view;
    switch (v.kind) {
      case "all":
        return t("All downloads");
      case "trash":
        return t("Trash");
      case "status":
        return { unfinished: t("Unfinished"), finished: t("Finished"), active: t("Active"), failed: t("Failed") }[v.id];
      case "category":
        return displayName(s.categories.find((c) => c.id === v.id)?.name ?? t("Category"));
      case "queue":
        return displayName(s.queues.find((q) => q.id === v.id)?.name ?? t("Queue"));
      case "grabber":
        return s.grabberProjects.find((g) => g.id === v.id)?.name ?? t("Grabber project");
    }
  });
}
