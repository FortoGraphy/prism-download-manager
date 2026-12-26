/** Wires the finished-download watcher to the extension APIs. */
import { api } from '../shared/api';
import { type DownloadToastMessage, FinishWatcher, TOAST_KEY, WATCH_KEY, type WatchSnapshot, type WatchTarget, handoffAccepted, toastEnabled } from '../shared/toast';
import { native } from './native';

export { handoffAccepted };

/** Send the toast to the handoff's tab (top frame); if it is gone, the active tab of the last window. */
export async function sendToast(target: WatchTarget, msg: DownloadToastMessage): Promise<void> {
  const opts = { frameId: 0 };
  if (target.tabId !== undefined) {
    try {
      await api.tabs.sendMessage(target.tabId, msg, opts);
      return;
    } catch {
      /* tab closed, navigated to a privileged page, or no content script */
    }
  }
  try {
    const [tab] = await api.tabs.query({ active: true, lastFocusedWindow: true });
    if (tab?.id !== undefined && !!tab.incognito === target.incognito) await api.tabs.sendMessage(tab.id, msg, opts);
  } catch {
    /* no page to show it on */
  }
}

async function loadWatch(): Promise<unknown> {
  const session = api.storage?.session;
  if (!session) return undefined;
  try {
    return (await session.get(WATCH_KEY))?.[WATCH_KEY];
  } catch {
    return undefined;
  }
}

async function saveWatch(snapshot: WatchSnapshot | undefined): Promise<void> {
  const session = api.storage?.session;
  if (!session) return;
  try {
    if (snapshot) await session.set({ [WATCH_KEY]: snapshot });
    else await session.remove(WATCH_KEY);
  } catch {
    /* session storage unavailable: the in-memory watch still works */
  }
}

export const finishWatcher = new FinishWatcher({
  enabled: async () => toastEnabled((await api.storage.local.get(TOAST_KEY))[TOAST_KEY]),
  status: async () => (await native.request({ type: 'status' }, { noLaunch: true, timeoutMs: 2500 })).items,
  toast: (target, msg) => {
    void sendToast(target, msg);
  },
  load: loadWatch,
  save: saveWatch,
});

/** A browser download was accepted: watch for its finish (when the toast setting is on). */
export function noteHandoff(tabId: number | undefined, incognito: boolean, since = Date.now()): void {
  finishWatcher.watch({ ...(tabId !== undefined ? { tabId } : {}), incognito }, since);
}
