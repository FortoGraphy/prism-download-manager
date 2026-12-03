/**
 * Media sniffing: observes responses (non-blocking `webRequest`) and keeps a
 * per-tab list of media (HLS/DASH manifests, progressive video/audio) in
 * `storage.session` so it survives service-worker restarts. Cleared when the
 * tab navigates.
 */
import { api } from '../shared/api';
import { type MediaItem, addMedia, classifyMedia, isIgnoredMediaUrl, mediaKey, mediaName, qualityFromUrl, streamRowCount, totalSize, visibleMedia } from '../shared/media';
import { parseAcceptRanges } from '../shared/preview-policy';
import { setTabCount } from './badge';
import { requestById } from './requests';

const SNIFF_TYPES = ['media', 'xmlhttprequest', 'other', 'object', 'main_frame', 'sub_frame'] as chrome.webRequest.ResourceType[];

const tabs = new Map<number, MediaItem[]>();
const loaded = new Map<number, Promise<MediaItem[]>>();
const persistTimers = new Map<number, ReturnType<typeof setTimeout>>();
const session = (api.storage as typeof api.storage & { session?: chrome.storage.StorageArea }).session;

const keyFor = (tabId: number) => `media:${tabId}`;

type TabMediaListener = (tabId: number) => void;
const mediaListeners = new Set<TabMediaListener>();

/**
 * Subscribe to "this tab's media list changed" - streams arriving as the user scrolls, a navigation clearing
 * the list. Popup windows use it so an open popup follows the page instead of freezing on what was sniffed
 * when it opened. Registering is idempotent per callback; returns the unsubscribe function.
 */
export function onTabMediaChanged(cb: TabMediaListener): () => void {
  mediaListeners.add(cb);
  return () => mediaListeners.delete(cb);
}

function notify(tabId: number): void {
  for (const cb of [...mediaListeners]) {
    try {
      cb(tabId);
    } catch {
      /* one listener failing must not stop the badge or the rest */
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
        const list = (r[keyFor(tabId)] as MediaItem[] | undefined) ?? [];
        // Items sniffed while loading take precedence.
        const cur = tabs.get(tabId);
        const merged = cur ? cur.reduce((acc, m) => addMedia(acc, m).list, list) : list;
        tabs.set(tabId, merged);
        return merged;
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

async function record(tabId: number, item: MediaItem): Promise<void> {
  const cur = await getTabMedia(tabId);
  const { list, changed } = addMedia(cur, item);
  if (!changed) return;
  tabs.set(tabId, list);
  persist(tabId);
  setTabCount(tabId, streamRowCount(list));
  notify(tabId);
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
      // Byte-range support is read off the response the page already made (206 or Accept-Ranges): an active
      // probe from us would need a CORS preflight that media CDNs do not answer.
      const ranged = parseAcceptRanges(
        d.statusCode,
        Object.fromEntries((d.responseHeaders ?? []).map((h) => [h.name.toLowerCase(), h.value ?? ''])),
      );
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
        ...(ranged && cls.kind !== 'hls' && cls.kind !== 'dash' ? { ranged: true } : {}),
        ...((d as { documentUrl?: string }).documentUrl || (d as { initiator?: string }).initiator
          ? { frameUrl: (d as { documentUrl?: string }).documentUrl ?? (d as { initiator?: string }).initiator! }
          : {}),
      };
      void record(d.tabId, item);
    },
    { urls: ['<all_urls>'], types: SNIFF_TYPES },
    ['responseHeaders'],
  );

  // New document in the tab → forget the previous page's media.
  api.webNavigation?.onCommitted.addListener((d) => {
    if (d.frameId === 0) clearTab(d.tabId, d.url);
  });
  // Single-page apps change views with no commit event; the list belongs to the *view*, so a route change
  // clears it exactly like a navigation does. Rows for a view nobody is looking at are stale by definition.
  api.webNavigation?.onHistoryStateUpdated.addListener((d) => {
    if (d.frameId === 0) clearTab(d.tabId, d.url);
  });
  api.tabs.onRemoved.addListener((tabId) => {
    tabs.delete(tabId);
    session?.remove(keyFor(tabId)).catch(() => {});
  });
}
