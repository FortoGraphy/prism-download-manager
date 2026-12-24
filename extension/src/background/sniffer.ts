/**
 * Media sniffing: observes responses (non-blocking `webRequest`) and keeps a
 * per-tab list of media (HLS/DASH manifests, progressive video/audio) in
 * `storage.session` so it survives service-worker restarts. Cleared when the
 * tab navigates, also when a single-page app moves to another view (#230).
 */
import { api } from '../shared/api';
import { type MediaItem, addMedia, classifyMedia, isIgnoredMediaUrl, mediaKey, mediaName, qualityFromUrl, streamRowCount, totalSize } from '../shared/media';
import { setTabCount } from './badge';
import { playerEndpoint } from './player';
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
  // HLS segments never show in the popup: only what does is worth a refresh.
  if (item.kind !== 'segment') notify(tabId);
}

function header(headers: chrome.webRequest.HttpHeader[] | undefined, name: string): string | undefined {
  return headers?.find((h) => h.name.toLowerCase() === name)?.value;
}

/**
 * A media player can start a new request for the redirected address. Match within one tab and
 * frame, and require a successful media response.
 */
const REDIRECT_TTL_MS = 15_000;
const redirects = new Map<string, { tab: number; frame: number; from: string; at: number }>();
const redirectKey = (tab: number, frame: number, url: string) => JSON.stringify([tab, frame, url]);

/** A new document in a frame (the whole tab for the top one): its earlier redirects are over. */
function forgetRedirects(tab: number, frame = 0): void {
  for (const [k, r] of redirects) if (r.tab === tab && (frame === 0 || r.frame === frame)) redirects.delete(k);
}

export function initSniffer(): void {
  api.webRequest.onBeforeRedirect.addListener(d => {
    if (d.tabId < 0 || !d.redirectUrl.startsWith('https:')) return;
    const from = requestById(d.requestId)?.originalUrl ?? d.url;
    if (!playerEndpoint(from)) return;
    const key = redirectKey(d.tabId, d.frameId, d.redirectUrl);
    const prev = redirects.get(key);
    const at = Date.now();
    const ambiguous = prev && at - prev.at < REDIRECT_TTL_MS && prev.from !== from;
    redirects.delete(key);
    redirects.set(key, { tab: d.tabId, frame: d.frameId, from: ambiguous ? '' : from, at });
    if (redirects.size > 100) redirects.delete(redirects.keys().next().value!);
  }, { urls: ['<all_urls>'], types: SNIFF_TYPES });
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
      const redirect = redirects.get(redirectKey(d.tabId, d.frameId, d.url));
      const originalUrl = (req?.tabId === d.tabId && req.frameId === d.frameId && req.url === d.url
        ? req.originalUrl : undefined) ?? (redirect && Date.now() - redirect.at < REDIRECT_TTL_MS ? redirect.from : undefined);
      const headers: Record<string, string> = {};
      if (req?.referer) headers.Referer = req.referer;
      if (req?.origin) headers.Origin = req.origin;
      const item: MediaItem = {
        key: mediaKey(d.url),
        ...(originalUrl && originalUrl !== d.url && originalUrl.startsWith('https:') &&
          cls.streamKind === 'direct' ? { originalUrl } : {}),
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
      void record(d.tabId, item);
    },
    { urls: ['<all_urls>'], types: SNIFF_TYPES },
    ['responseHeaders'],
  );

  // New document in the tab → forget the previous page's media.
  api.webNavigation?.onCommitted.addListener((d) => {
    forgetRedirects(d.tabId, d.frameId);
    if (d.frameId !== 0) return;
    pages.set(d.tabId, pageOf(d.url));
    clearTab(d.tabId, d.url);
  });
  // A single-page app shows another view without loading a page (Dragonchan12, #230): the list
  // belongs to the view. Only a new address counts, a #fragment change doesn't; nor does the first
  // change after a worker restart, when the previous address isn't known.
  api.webNavigation?.onHistoryStateUpdated?.addListener((d) => {
    if (d.frameId !== 0) return;
    const page = pageOf(d.url);
    const before = pages.get(d.tabId);
    pages.set(d.tabId, page);
    if (before !== undefined && before !== page) clearTab(d.tabId, d.url);
  });
  api.tabs.onRemoved.addListener((tabId) => {
    forgetRedirects(tabId);
    tabs.delete(tabId);
    pages.delete(tabId);
    session?.remove(keyFor(tabId)).catch(() => {});
  });
}
