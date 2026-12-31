/** Keyboard shortcut: the download menu of the video that is playing, in whichever frame it is. */
import { api } from '../shared/api';

export async function downloadPlayingVideo(tab: chrome.tabs.Tab | undefined): Promise<boolean> {
  const tabId = tab?.id ?? (await api.tabs.query({ active: true, lastFocusedWindow: true }))[0]?.id;
  if (tabId === undefined) return false;
  const frames = (await api.webNavigation.getAllFrames({ tabId })) ?? [];
  // Frames without the content script (or gone meanwhile) don't answer: nothing plays there.
  const ask = (frameId: number, kind: string): Promise<unknown> => api.tabs.sendMessage(tabId, { kind }, { frameId }).catch(() => undefined);
  const scores = await Promise.all(frames.map(async (f) => ({ frameId: f.frameId, score: Number(await ask(f.frameId, 'playingVideo')) || 0 })));
  const best = scores.reduce((a, b) => (b.score > a.score ? b : a), { frameId: -1, score: 0 });
  if (best.score <= 0) return false;
  return !!((await ask(best.frameId, 'downloadPlaying')) as { ok?: boolean } | undefined)?.ok;
}

export function initShortcut(): void {
  api.commands?.onCommand.addListener((command, tab) => {
    if (command === 'download-video') void downloadPlayingVideo(tab).catch((e) => console.warn('[prism] shortcut failed', e));
  });
}
