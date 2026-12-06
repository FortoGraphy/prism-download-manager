import { useShallow } from "zustand/react/shallow";
import { buildRows } from "../lib/groups";
import { t } from "../lib/i18n";
import { displayName, matchesFilter } from "../lib/present";
import { type AppState, useApp, visibleItems } from "../lib/store";
import { type StatusFilter, useUi } from "../lib/ui";

/** Ordered ids for the sidebar view + title-row status filter + search. */
export function listIds(s: AppState, filter: StatusFilter): string[] {
  const list = visibleItems(s);
  if (filter === "missing") return list.filter((i) => isMissing(s, i.id)).map((i) => i.id);
  return (filter === "all" ? list : list.filter((i) => matchesFilter(s.progress[i.id]?.status ?? i.status, filter))).map((i) => i.id);
}

/** Keys of the groups the list shows (`lib/groups.ts`), open or not. */
export function listGroupKeys(s: AppState, filter: StatusFilter): string[] {
  const a = s.settings?.appearance;
  const rows = buildRows(listIds(s, filter), (id) => s.items[id]?.fileName ?? "", {
    similar: a?.groupSimilar ?? false,
    custom: a?.customGroups ?? [],
    open: new Set(),
  });
  return rows.filter((r) => r.kind === "group").map((r) => r.key);
}

/** A finished download whose file is no longer where it was saved (#225). */
export function isMissing(s: Pick<AppState, "missing" | "items" | "progress">, id: string): boolean {
  const item = s.items[id];
  return !!s.missing[id] && !!item && (s.progress[id]?.status ?? item.status) === "completed";
}

/** Same as listIds, re-rendering only when the ordered list actually changes. */
export function useVisibleIds(): string[] {
  const filter = useUi((s) => s.filter);
  return useApp(useShallow((s) => listIds(s, filter)));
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
