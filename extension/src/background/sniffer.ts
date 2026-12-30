/**
 * Media sniffing: observes responses (non-blocking `webRequest`) and keeps a
 * per-tab list of media (HLS/DASH manifests, progressive video/audio) in
 * `storage.session` so it survives service-worker restarts. Cleared when the
 * tab navigates, also when a single-page app moves to another view (#230).
 */
import { api } from '../shared/api';
import { type MediaItem, addMedia, classifyMedia, isIgnoredMediaUrl, mediaKey, mediaName, qualityFromUrl, streamRowCount, totalSize } from '../shared/media';
import { setTabCount } from './badge';
import { requestById } from './requests';

const SNIFF_TYPES = ['media', 'xmlhttprequest', 'other', 'object', 'main_frame', 'sub_frame'] as chrome.webRequest.ResourceType[];

const tabs = new Map<number, MediaItem[]>();
const loaded = new Map<number, Promise<MediaItem[]>>();
const persistTimers = new Map<number, ReturnType<typeof setTimeout>>();
const session = (api.storage as typeof api.storage & { session?: chrome.storage.StorageArea }).session;

const keyFor = (tabId: number) => `media:${tabId}`;

/** The page each tab shows (without its #fragment), to tell a single-page app's new view from a scroll. */
const pages = new Map<number, string>();
const pageOf = (url: string) => url.split('#')[0]!;
export const tabPage = (tabId: number) => pages.get(tabId);
// Attribution stays in memory. A worker restart leaves old session entries unattributed.
const sourcePages = new WeakMap<MediaItem, string>();
export const mediaSourcePage = (item: MediaItem) => sourcePages.get(item);

type TabMediaListener = (tabId: number) => void;
const listeners = new Set<TabMediaListener>();

/** Called when a tab's list changes (a stream arrives, a navigation clears it): an open popup follows the page. */
export function onTabMediaChanged(cb: TabMediaListener): void {
  listeners.add(cb);
}

function notify(tabId: number): void {
  for (const cb of listeners) {
    try {
      cb(tabId);
    } catch {
      // The badge and the other listeners still run.
    }
  }
}

/** The tab's media list (loads from session storage after a worker restart). */
export function getTabMedia(tabId: number): Promise<MediaItem[]> {
  const mem = tabs.get(tabId);
  if (mem) return Promise.resolve(mem);
  let p = loaded.get(tabId);
  if (!p) {
    p = (session ? session.get(keyFor(tabId)) : Promise.resolve({} as Record<string, unknown>))
      .then((r) => {
        // Navigation may already have replaced this list while storage was loading.
        const current = tabs.get(tabId);
        if (current) return current;
        const list = (r[keyFor(tabId)] as MediaItem[] | undefined) ?? [];
        tabs.set(tabId, list);
        return list;
      })
      .catch(() => tabs.get(tabId) ?? [])
      .finally(() => loaded.delete(tabId));
    loaded.set(tabId, p);
  }
  return p;
}

function persist(tabId: number): void {
  clearTimeout(persistTimers.get(tabId));
  persistTimers.set(
    tabId,
    setTimeout(() => {
      persistTimers.delete(tabId);
      const list = tabs.get(tabId) ?? [];
      if (!session) return;
      (list.length ? session.set({ [keyFor(tabId)]: list }) : session.remove(keyFor(tabId))).catch(() => {});
    }, 250),
  );
}

export function clearTab(tabId: number, keepUrl?: string): void {
  const cur = tabs.get(tabId) ?? [];
  const kept = keepUrl ? cur.filter((m) => m.url === keepUrl) : [];
  tabs.set(tabId, kept);
  persist(tabId);
  setTabCount(tabId, streamRowCount(kept));
  if (cur.length !== kept.length) notify(tabId);
}

async function record(tabId: number, item: MediaItem, sourcePage?: string): Promise<void> {
  await getTabMedia(tabId);
  const cur = tabs.get(tabId) ?? [];
  if (sourcePage && pageOf(sourcePage) !== pageOf(pages.get(tabId) ?? '')) return;
  const previous = cur.find((m) => m.key === item.key);
  const previousPage = previous && sourcePages.get(previous);
  // Reobserving a stream after a background restart uses the fresh request context.
  // The restored record could have come with a different player and headers.
  const refreshed = sourcePage && (!previousPage || pageOf(previousPage) !== pageOf(sourcePage));
  const prior = previous && refreshed ? cur.filter((m) => m !== previous) : cur;
  const { list, changed } = addMedia(prior, item);
  const added = list.find((m) => m.key === item.key);
  const page = refreshed ? sourcePage : previousPage;
  if (added && page) sourcePages.set(added, page);
  if (!changed) return;
  tabs.set(tabId, list);
  persist(tabId);
  setTabCount(tabId, streamRowCount(list));
  // HLS segments never show in the popup: only what does is worth a refresh.
  if (item.kind !== 'segment') notify(tabId);
}

function header(headers: chrome.webRequest.HttpHeader[] | undefined, name: string): string | undefined {
  return headers?.find((h) => h.name.toLowerCase() === name)?.value;
}

export function initSniffer(): void {
  api.webRequest.onHeadersReceived.addListener(
    (d) => {
      if (d.tabId < 0 || d.statusCode < 200 || d.statusCode >= 300) return;
      if (isIgnoredMediaUrl(d.url)) return;
      const contentType = header(d.responseHeaders, 'content-type');
      const cls = classifyMedia({ url: d.url, contentType, resourceType: d.type });
      if (!cls) return;
      // A top-level HTML-ish navigation is never media; a direct .mp4 navigation is.
      const size = totalSize(d.statusCode, header(d.responseHeaders, 'content-length'), header(d.responseHeaders, 'content-range'));
      const req = requestById(d.requestId);
      const headers: Record<string, string> = {};
      if (req?.referer) headers.Referer = req.referer;
      if (req?.origin) headers.Origin = req.origin;
      const item: MediaItem = {
        key: mediaKey(d.url),
        url: d.url,
        kind: cls.kind,
        streamKind: cls.streamKind,
        name: mediaName(d.url, cls.kind),
        ts: Date.now(),
        ...(contentType ? { mime: contentType.split(';')[0]!.trim() } : {}),
        ...(size !== undefined && cls.kind !== 'hls' && cls.kind !== 'dash' ? { size } : {}),
        ...(qualityFromUrl(d.url) ? { quality: qualityFromUrl(d.url)! } : {}),
        ...(Object.keys(headers).length ? { headers } : {}),
        ...((d as { documentUrl?: string }).documentUrl || (d as { initiator?: string }).initiator
          ? { frameUrl: (d as { documentUrl?: string }).documentUrl ?? (d as { initiator?: string }).initiator! }
          : {}),
      };
      void record(d.tabId, item, req?.tabPage);
    },
    { urls: ['<all_urls>'], types: SNIFF_TYPES },
    ['responseHeaders'],
  );

  // New document in the tab → forget the previous page's media.
  api.webNavigation?.onCommitted.addListener((d) => {
    if (d.frameId !== 0) return;
    pages.set(d.tabId, d.url);
    clearTab(d.tabId, d.url);
  });
  // A single-page app shows another view without loading a page (Dragonchan12, #230): the list
  // belongs to the view. Keep it across fragment changes when the prior route is known.
  api.webNavigation?.onHistoryStateUpdated?.addListener((d) => {
    if (d.frameId !== 0) return;
    const page = pageOf(d.url);
    const before = pages.get(d.tabId);
    pages.set(d.tabId, d.url);
    if (before === undefined || pageOf(before) !== page) clearTab(d.tabId, d.url);
  });
  api.tabs.onRemoved.addListener((tabId) => {
    tabs.delete(tabId);
    pages.delete(tabId);
    session?.remove(keyFor(tabId)).catch(() => {});
  });
  // A background restart does not navigate already-open tabs. Seed the page map
  // for future requests, keeping any navigation already observed by the listeners.
  void api.tabs.query({}).then((knownTabs) => {
    for (const { id, url } of knownTabs) {
      if (id !== undefined && url && !pages.has(id)) pages.set(id, url);
    }
  }).catch(() => {});
}
