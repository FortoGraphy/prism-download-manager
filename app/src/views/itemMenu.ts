// Context menu for one or more downloads (right-click, "…" button).

import { actions, userGroups } from "../lib/actions";
import { api } from "../lib/api";
import { customGroupId, groupLabel, type ListRow } from "../lib/groups";
import { t } from "../lib/i18n";
import { GIF_MAX_SECONDS, PRESETS, presetLabel, quickTargets, TARGET_NAMES } from "../lib/media";
import { canPause, canResume, displayName } from "../lib/present";
import { useApp } from "../lib/store";
import { mediaPath, openTools, quickConvert } from "../lib/tools";
import { attempt, type MenuEntry, useUi } from "../lib/ui";
import { propertiesLabel, showInFolderLabel } from "../lib/platform";

export function itemMenu(ids: string[]): MenuEntry[] {
  const st = useApp.getState();
  const list = ids.map((id) => st.items[id]).filter(Boolean);
  if (!list.length) return [];
  const one = list.length === 1 ? list[0] : null;
  const ui = useUi.getState();
  const trash = list.every((i) => i.trashed);

  if (trash) {
    return [
      { label: t("Restore"), icon: "retry", onSelect: () => actions.restore(ids) },
      { separator: true },
      { label: t("Delete permanently…"), icon: "delete", danger: true, kbd: "Del", onSelect: () => ui.openDialog({ kind: "delete", ids, trash: true }) },
    ];
  }

  const done = one?.status === "completed";
  const inQueue = list.some((i) => i.queueId);
  const queueEntries: MenuEntry[] = [
    ...st.queues.map((q) => ({
      label: displayName(q.name),
      checked: list.every((i) => i.queueId === q.id),
      onSelect: () => actions.moveToQueue(ids, q.id),
    })),
    { separator: true },
    { label: t("Remove from queue"), disabled: !inQueue, onSelect: () => actions.moveToQueue(ids, null) },
  ];

  // Groups of the user's own in the list.
  const groups = userGroups();
  const grouped = list.some((i) => groups.some((g) => g.items.includes(i.id)));
  const groupEntries: MenuEntry[] = [
    { label: t("New group…"), icon: "plus", onSelect: () => ui.openDialog({ kind: "group", ids }) },
    ...(groups.length ? [{ separator: true } as const] : []),
    ...groups.map((g) => ({
      label: g.name || groupLabel(g.items.map((id) => st.items[id]?.fileName ?? "")),
      checked: ids.every((id) => g.items.includes(id)),
      onSelect: () => actions.group(ids, { groupId: g.id }),
    })),
    { separator: true },
    { label: t("Remove from group"), disabled: !grouped, onSelect: () => actions.ungroup(ids) },
  ];

  // A finished picture, song or video: convert it, or make it smaller for a size limit.
  const media = mediaPath(one);
  const tools: MenuEntry[] =
    media && one
      ? [
          { separator: true },
          {
            label: t("Convert to"),
            icon: "convert",
            submenu: [
              ...quickTargets(one.fileName)
                // A GIF only for short clips (when the length is known).
                .filter((x) => x !== "gif" || (one.media?.duration ?? 0) <= GIF_MAX_SECONDS)
                .map((x) => ({ label: TARGET_NAMES[x], onSelect: () => void quickConvert(one, x) })),
              { separator: true },
              { label: t("More…"), onSelect: () => openTools({ tab: "convert", paths: [media] }) },
            ],
          },
          {
            label: t("Make smaller"),
            icon: "shrink",
            submenu: [
              ...PRESETS.map((p) => ({ label: presetLabel(p.id), onSelect: () => openTools({ tab: "shrink", paths: [media], preset: p.id }) })),
              { separator: true },
              { label: t("Custom size…"), onSelect: () => openTools({ tab: "shrink", paths: [media], preset: "custom" }) },
            ],
          },
        ]
      : [];

  return [
    { label: t("Open"), icon: "open-file", kbd: "Enter", disabled: !done, onSelect: () => one && actions.open(one.id) },
    { label: showInFolderLabel(), icon: "folder-open", disabled: !one, onSelect: () => one && actions.reveal(one.id) },
    ...tools,
    { separator: true },
    { label: t("Resume"), icon: "resume", disabled: !list.some((i) => canResume(i.status) || i.status === "queued"), onSelect: () => actions.resume(ids) },
    { label: t("Pause"), icon: "pause", kbd: "Space", disabled: !list.some((i) => canPause(i.status)), onSelect: () => actions.pause(ids) },
    {
      label: t("Download again"),
      icon: "download-again",
      // Starting over replaces a finished file that's still on disk: ask first, then.
      onSelect: () => (list.some((i) => i.status === "completed" && !st.missing[i.id]) ? ui.openDialog({ kind: "redownload", ids }) : actions.redownload(ids)),
    },
    { label: t("Refresh download address…"), icon: "refresh-url", disabled: !one || done, onSelect: () => one && ui.openDialog({ kind: "refreshUrl", id: one.id }) },
    { label: t("Speed limit…"), icon: "speed-limiter", onSelect: () => ui.openDialog({ kind: "speedLimit", ids }) },
    { separator: true },
    { label: t("Move to folder…"), icon: "folder-open", onSelect: () => void actions.moveToFolder(ids) },
    { label: t("Move to queue"), icon: "queue", submenu: queueEntries },
    { label: t("Move up in queue"), icon: "chevron-up", disabled: !inQueue, onSelect: () => actions.moveInQueue(ids, -1) },
    { label: t("Move down in queue"), icon: "chevron-down", disabled: !inQueue, onSelect: () => actions.moveInQueue(ids, 1) },
    { label: t("Group"), icon: "batch", submenu: groupEntries },
    { separator: true },
    { label: ids.length > 1 ? t("Copy links") : t("Copy link"), icon: "copy", kbd: "Ctrl C", onSelect: () => void actions.copyLinks(ids) },
    { label: t("Details"), icon: "activity", disabled: !one, onSelect: () => one && actions.details(one.id) },
    {
      label: t("Keep in list"),
      icon: "lock-closed",
      checked: list.length > 0 && list.every((i) => i.pinned),
      onSelect: () => void attempt(api.setPinned(ids, !list.every((i) => i.pinned)), t("Could not change the download")),
    },
    { label: propertiesLabel(), icon: "properties", kbd: "F2", disabled: !one, onSelect: () => one && ui.openDialog({ kind: "properties", id: one.id }) },
    { separator: true },
    { label: t("Delete"), icon: "delete", kbd: "Del", danger: true, onSelect: () => actions.requestDelete(ids) },
    { label: t("Delete with files…"), icon: "delete-completed", danger: true, onSelect: () => actions.requestDelete(ids, true) },
  ];
}

/** Context menu for a group's row in the list: the group's own entries, then those for `ids`
 *  (all of the group, or the selection it's part of). */
export function groupMenu(row: Extract<ListRow, { kind: "group" }>, ids: string[]): MenuEntry[] {
  const ui = useUi.getState();
  const groupId = customGroupId(row.key);
  return [
    { label: row.open ? t("Collapse") : t("Expand"), icon: row.open ? "chevron-up" : "chevron-down", onSelect: () => ui.toggleGroup(row.key) },
    ...(groupId
      ? [
          { label: t("Rename group…"), icon: "rename" as const, onSelect: () => ui.openDialog({ kind: "group", ids: row.ids, groupId }) },
          { label: t("Ungroup"), icon: "close" as const, onSelect: () => actions.ungroup(row.ids) },
        ]
      : []),
    { separator: true },
    ...itemMenu(ids),
  ];
}
