import { useShallow } from "zustand/react/shallow";
import { type ColumnFilters, hasColumnFilters, matchesColumnFilters } from "../lib/columnFilters";
import { t } from "../lib/i18n";
import { displayName, matchesFilter } from "../lib/present";
import { type AppState, useApp, visibleItems } from "../lib/store";
import { type StatusFilter, useUi } from "../lib/ui";

/** Ordered ids for the sidebar view + title-row status filter + search + column filters. */
export function listIds(s: AppState, filter: StatusFilter, columnFilters?: ColumnFilters, columnFiltersEnabled = true): string[] {
  const list = visibleItems(s);
  const filtered =
    filter === "missing"
      ? list.filter((i) => isMissing(s, i.id))
      : filter === "all"
        ? list
        : list.filter((i) => matchesFilter(s.progress[i.id]?.status ?? i.status, filter));
  if (!columnFiltersEnabled || !hasColumnFilters(columnFilters)) return filtered.map((i) => i.id);
  const now = Date.now();
  return filtered.filter((i) => matchesColumnFilters(i, s.progress[i.id], columnFilters!, now)).map((i) => i.id);
}

/** A finished download whose file is no longer where it was saved (#225). */
export function isMissing(s: Pick<AppState, "missing" | "items" | "progress">, id: string): boolean {
  const item = s.items[id];
  return !!s.missing[id] && !!item && (s.progress[id]?.status ?? item.status) === "completed";
}

/** Same as listIds, re-rendering only when the ordered list actually changes. */
export function useVisibleIds(): string[] {
  const filter = useUi((s) => s.filter);
  const columnFilters = useUi((s) => s.columnFilters);
  const columnFiltersEnabled = useApp((s) => s.settings?.appearance.columnFilters ?? true);
  return useApp(useShallow((s) => listIds(s, filter, columnFilters, columnFiltersEnabled)));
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
