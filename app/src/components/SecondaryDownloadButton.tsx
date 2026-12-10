import { Icon } from "../design/icons";
import { t } from "../lib/i18n";
import { displayName } from "../lib/present";
import { useApp } from "../lib/store";
import type { Queue, SecondaryDownloadAction, StartMode } from "../lib/types";
import type { MenuEntry } from "../lib/ui";
import { openMenuAt } from "./MenuHost";

function resolveAction(preference: SecondaryDownloadAction | undefined, queues: Queue[]) {
  if (!preference || preference.type === "later") return { type: "later" } as const;
  const queue = preference.type === "queue" ? queues.find((q) => q.id === preference.queueId) : undefined;
  if (queue) return { type: "queue", queue } as const;
  return queues.length ? { type: "queuePicker" } as const : { type: "later" } as const;
}

export function SecondaryDownloadButton({ disabled, onStart, shortLater, startAllNow, queueUnavailableReason }: {
  disabled: boolean;
  onStart: (mode: StartMode) => void;
  shortLater?: boolean;
  startAllNow?: boolean;
  queueUnavailableReason?: string;
}) {
  const preference = useApp((s) => queueUnavailableReason ? undefined : s.settings?.downloads.secondaryAction);
  const queues = useApp((s) => s.queues);
  const action = resolveAction(preference, queues);
  const addToQueue = t("Add to queue");
  const later = t("Download later");
  const label = action.type === "queue" ? t("Add to {queue}", { queue: displayName(action.queue.name) })
    : action.type === "queuePicker" ? addToQueue : shortLater ? t("Later") : later;

  const openPicker = (target: HTMLElement) => {
    const currentQueues = useApp.getState().queues;
    if (currentQueues.length) openMenuAt(target, [{ heading: addToQueue }, ...queueEntries(target, currentQueues)]);
    else onStart({ type: "later" });
  };
  const queueEntries = (target: HTMLElement, choices: Queue[]): MenuEntry[] => choices.map((q) => ({
    label: displayName(q.name),
    icon: q.running ? "start-queue" : "queue",
    onSelect: () => {
      if (useApp.getState().queues.some((current) => current.id === q.id)) onStart({ type: "queue", queueId: q.id });
      else openPicker(target);
    },
  }));

  return (
    <div className="split secondary-download">
      <button type="button" className="btn" disabled={disabled} title={label} aria-haspopup={action.type === "queuePicker" ? "menu" : undefined}
        onClick={(e) => {
          const current = useApp.getState();
          const selected = resolveAction(queueUnavailableReason ? undefined : current.settings?.downloads.secondaryAction, current.queues);
          if (selected.type === "queuePicker") openPicker(e.currentTarget);
          else if (selected.type === "queue") onStart({ type: "queue", queueId: selected.queue.id });
          else onStart({ type: "later" });
        }}
      >
        <Icon name={action.type === "later" ? "status-scheduled" : "queue"} size={15} />
        <span className="secondary-download__label">{label}</span>
      </button>
      <button type="button" className="btn" disabled={disabled} aria-label={t("More start options")} aria-haspopup="menu"
        onClick={(e) => {
          const entries: MenuEntry[] = [];
          if (startAllNow) entries.push({ label: t("Start all now"), icon: "download", onSelect: () => onStart({ type: "now" }) });
          entries.push({ label: later, icon: "status-scheduled", onSelect: () => onStart({ type: "later" }) });
          if (queueUnavailableReason) {
            entries.push({ label: queueUnavailableReason, icon: "queue", disabled: true });
          } else {
            const choices = queueEntries(e.currentTarget, useApp.getState().queues);
            if (choices.length && shortLater) entries.push({ heading: addToQueue }, ...choices);
            else if (choices.length) entries.push({ label: addToQueue, icon: "queue", submenu: choices });
          }
          openMenuAt(e.currentTarget, entries);
        }}
      >
        <Icon name="chevron-down" size={13} strokeWidth={2.2} />
      </button>
    </div>
  );
}
