/**
 * Media sniffing: observes responses (non-blocking `webRequest`) and keeps per-tab:
 *  - media items (HLS/DASH manifests, progressive video/audio) in `storage.session`
 *  - disguised/extensionless manifest candidates (`maybe` queue, inspected via fetch)
 *  - ranged/MSE/JS-fetched media pool (`ranged`, correlated to blob players via MP4 header reads)
 *  - external subtitle tracks (`subs`, merged with DOM `<track>` elements)
 *
 * Cleared when the tab navigates, including SPA view changes (#230).
 * Never fetches manifests or byte ranges for excluded or account-locking sites.
 */
import { api } from '../shared/api';
import {
  MAX_CANDIDATE_MANIFEST_BYTES,
  isAmbiguousManifestCandidate,
  parseManifestBody,
} from '../shared/manifest';
import {
  type MediaItem,
  MIN_DIRECT_MEDIA_BYTES,
  addMedia,
  classifyMedia,
  isIgnoredMediaUrl,
  mediaKey,
  mediaName,
  qualityFromUrl,
  streamRowCount,
  stripByteRangeParams,
  totalSize,
} from '../shared/media';
import { dedupeResignedLoads, pickPlayedMedia } from '../shared/media-match';
import { type PlayerHint, parseMp4Head, scoreMp4Match } from '../shared/mp4';
import { isExcluded, locksAccount } from '../shared/rules';
import { type SubtitleItem, inferSubtitleMeta, isSubtitleResponse } from '../shared/subtitles';
import { setTabCount } from './badge';
import { requestById, requestByUrl } from './requests';
import { peekState } from './state';

const SNIFF_TYPES = ['media', 'xmlhttprequest', 'other', 'object', 'main_frame', 'sub_frame'] as chrome.webRequest.ResourceType[];
const MAX_MAYBE_PER_TAB = 20;
const MAX_RANGED_PER_TAB = 40;
const MAX_SUBS_PER_TAB = 32;
const FETCH_TIMEOUT_MS = 5000;

interface RangedEntry {
  url: string;
  key: string;
  kind: 'video' | 'audio';
  mime: string;
  size: number;
  frameId: number;
  frameUrl?: string;
  headers?: Record<string, string>;
  sentCookie?: string;
  ts: number;
}

const tabs = new Map<number, MediaItem[]>();
const rangedByTab = new Map<number, RangedEntry[]>();
const subsByTab = new Map<number, SubtitleItem[]>();
const maybeSeenByTab = new Map<number, Set<string>>();
const probedManifests = new Set<string>();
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

function blockedFromActiveFetch(url: string, frameUrl?: string): boolean {
  if (locksAccount(url, frameUrl)) return true;
  const st = peekState();
  if (!st) return false;
  if (isExcluded([url, frameUrl], st.settings.excludedSites)) return true;
  if (st.pausedSites?.length && isExcluded([url, frameUrl], st.pausedSites)) return true;
  return false;
}

async function fetchWithTimeout(url: string, init: RequestInit, timeoutMs = FETCH_TIMEOUT_MS): Promise<Response | null> {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), timeoutMs);
  try {
    return await fetch(url, { ...init, signal: controller.signal });
  } catch {
    return null;
  } finally {
    clearTimeout(timer);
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

/** External subtitle tracks sniffed on `tabId` (optionally preferring `frameId`). */
export function getTabSubtitles(tabId: number, frameId?: number): SubtitleItem[] {
  const list = subsByTab.get(tabId) ?? [];
  if (frameId === undefined) return list.slice();
  const same = list.filter((s) => s.frameId === frameId);
  return same.length ? same : list.slice();
}

/** Ranged/MSE/JS-fetched candidate files kept separately from the main list. */
export function getTabRanged(tabId: number): RangedEntry[] {
  return (rangedByTab.get(tabId) ?? []).slice();
}

/** Read at most `len` bytes from `url` starting at `start` via HTTP Range. */
async function readRangeBytes(url: string, start: number, len: number): Promise<Uint8Array | null> {
  const resp = await fetchWithTimeout(url, {
    credentials: 'include',
    headers: { Range: `bytes=${start}-${start + len - 1}` },
  });
  if (!resp || !resp.ok || (resp.status !== 206 && start > 0) || !resp.body) return null;
  const reader = resp.body.getReader();
  const chunks: Uint8Array[] = [];
  let got = 0;
  try {
    while (got < len) {
      const { done, value } = await reader.read();
      if (done || !value) break;
      chunks.push(value);
      got += value.length;
    }
  } catch {
    return null;
  } finally {
    reader.cancel().catch(() => {});
  }
  const out = new Uint8Array(Math.min(got, len));
  let offset = 0;
  for (const c of chunks) {
    const take = Math.min(c.length, out.length - offset);
    out.set(c.subarray(0, take), offset);
    offset += take;
    if (offset >= out.length) break;
  }
  return out;
}

/**
 * Correlate a hovered `blob:` / MSE player element against ranged/JS-fetched
 * media candidates in the same tab by reading tiny MP4 headers (`mvhd`/`mehd`/`hdlr`/`tkhd`).
 * Skips excluded and account-locking sites entirely.
 */
export async function matchRangedForPlayer(
  tabId: number,
  player: PlayerHint,
  pageUrl?: string,
  frameId?: number,
): Promise<MediaItem | undefined> {
  const entries = dedupeResignedLoads(
    (rangedByTab.get(tabId) ?? []).filter((e) => (player.isAudio ? e.kind === 'audio' : e.kind === 'video')),
  )
    .slice()
    .sort((a, b) => {
      if (frameId !== undefined) {
        const af = a.frameId === frameId ? 0 : 1;
        const bf = b.frameId === frameId ? 0 : 1;
        if (af !== bf) return af - bf;
      }
      return b.size - a.size;
    })
    .slice(0, 8);
  if (!entries.length) return undefined;
  const matched: Array<{ entry: RangedEntry; score: number; height: number; duration: number; url: string; kind: 'video' | 'audio'; ts: number; size: number; frameId: number }> = [];
  for (const entry of entries) {
    if (blockedFromActiveFetch(entry.url, entry.frameUrl ?? pageUrl)) continue;
    if (player.isAudio && !/mp4|m4a/i.test(entry.mime)) {
      matched.push({ entry, score: 20, height: 0, duration: 0, url: entry.url, kind: entry.kind, ts: entry.ts, size: entry.size, frameId: entry.frameId });
      continue;
    }
    const head = await parseMp4Head((start, len) => readRangeBytes(entry.url, start, len), entry.size);
    if (!head) continue;
    const score = scoreMp4Match(head, player);
    if (score >= 0) {
      matched.push({ entry, score, height: head.height, duration: Math.round(head.duration), url: entry.url, kind: entry.kind, ts: entry.ts, size: entry.size, frameId: entry.frameId });
    }
  }
  if (!matched.length) return undefined;
  const chosen = pickPlayedMedia(matched, { ...player, frameId });
  const best = chosen.pick ?? (chosen.several ? undefined : matched.sort((a, b) => b.score - a.score)[0]);
  if (!best) return undefined;
  const e = best.entry;
  return {
    key: e.key,
    url: e.url,
    kind: e.kind,
    streamKind: 'direct',
    name: mediaName(e.url, e.kind),
    mime: e.mime,
    size: e.size,
    ...(best.height > 0 ? { quality: `${best.height}p` } : {}),
    ...(best.duration > 0 ? { duration: best.duration } : {}),
    ...(e.headers ? { headers: e.headers } : {}),
    ...(e.frameUrl ? { frameUrl: e.frameUrl } : {}),
    ...(e.sentCookie ? { sentCookie: e.sentCookie } : {}),
    frameId: e.frameId,
    ts: e.ts,
  };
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
  rangedByTab.delete(tabId);
  subsByTab.delete(tabId);
  maybeSeenByTab.delete(tabId);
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

function recordRanged(tabId: number, entry: RangedEntry): void {
  let list = rangedByTab.get(tabId);
  if (!list) {
    list = [];
    rangedByTab.set(tabId, list);
  }
  const idx = list.findIndex((e) => e.key === entry.key);
  if (idx >= 0) {
    if (entry.size > list[idx]!.size) list[idx] = entry;
    return;
  }
  list.push(entry);
  if (list.length > MAX_RANGED_PER_TAB) list.shift();
}

function recordSubtitle(tabId: number, sub: SubtitleItem): void {
  let list = subsByTab.get(tabId);
  if (!list) {
    list = [];
    subsByTab.set(tabId, list);
  }
  if (list.some((s) => s.url === sub.url)) return;
  list.push(sub);
  if (list.length > MAX_SUBS_PER_TAB) list.shift();
}

function header(headers: chrome.webRequest.HttpHeader[] | undefined, name: string): string | undefined {
  return headers?.find((h) => h.name.toLowerCase() === name)?.value;
}

/**
 * Fetch and inspect a manifest (known HLS/DASH or ambiguous `maybe` candidate)
 * to populate heights, duration, DRM, live, child URIs, and skip trick-play playlists.
 */
async function inspectManifest(
  tabId: number,
  url: string,
  base: Omit<MediaItem, 'kind' | 'streamKind' | 'name'> & { kind?: 'hls' | 'dash' },
): Promise<void> {
  if (blockedFromActiveFetch(url, base.frameUrl)) {
    if (base.kind) {
      await record(tabId, {
        ...base,
        kind: base.kind,
        streamKind: base.kind,
        name: mediaName(url, base.kind),
      });
    }
    return;
  }
  if (probedManifests.has(url)) return;
  probedManifests.add(url);
  if (probedManifests.size > 400) probedManifests.clear();

  const resp = await fetchWithTimeout(url, { credentials: 'include' });
  let text = '';
  if (resp?.ok) {
    const len = Number(resp.headers.get('content-length') ?? 0);
    if (len > MAX_CANDIDATE_MANIFEST_BYTES) {
      resp.body?.cancel().catch(() => {});
    } else if (resp.body?.getReader) {
      const reader = resp.body.getReader();
      const decoder = new TextDecoder();
      let total = 0;
      let checkedPrefix = false;
      try {
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          total += value.byteLength;
          if (total > MAX_CANDIDATE_MANIFEST_BYTES) {
            text = '';
            break;
          }
          text += decoder.decode(value, { stream: true });
          if (!checkedPrefix && text.length >= 64) {
            checkedPrefix = true;
            const head = text.replace(/^\uFEFF/, '').trimStart();
            if (!head.startsWith('#EXTM3U') && !head.startsWith('<')) {
              text = '';
              break;
            }
          }
        }
        if (text) text += decoder.decode();
      } catch {
        text = '';
      } finally {
        reader.cancel().catch(() => {});
      }
    } else {
      try {
        text = await resp.text();
      } catch {
        text = '';
      }
    }
  }

  const parsed = text && text.length <= MAX_CANDIDATE_MANIFEST_BYTES ? parseManifestBody(text, url) : null;
  if (parsed?.trickPlay) return;

  const kind = parsed?.kind ?? base.kind;
  if (!kind) return; // Ambiguous `maybe` candidate turned out not to be a manifest.

  const topHeight = parsed?.heights[0];
  const item: MediaItem = {
    ...base,
    kind,
    streamKind: kind,
    name: mediaName(url, kind),
    ...(topHeight ? { quality: `${topHeight}p` } : base.quality ? { quality: base.quality } : {}),
    ...(parsed?.drm ? { drm: true } : {}),
    ...(parsed?.live ? { live: true } : {}),
    ...(parsed?.duration ? { duration: parsed.duration } : {}),
    ...(parsed?.heights.length ? { heights: parsed.heights } : {}),
    ...(parsed?.children.length ? { children: parsed.children } : {}),
  };
  await record(tabId, item);
}

export function initSniffer(): void {
  api.webRequest.onHeadersReceived.addListener(
    (d) => {
      if (d.tabId < 0 || d.statusCode < 200 || d.statusCode >= 300) return;
      if (isIgnoredMediaUrl(d.url)) return;
      const contentType = header(d.responseHeaders, 'content-type');
      const contentLength = header(d.responseHeaders, 'content-length');
      const contentRange = header(d.responseHeaders, 'content-range');
      const req = requestById(d.requestId) ?? requestByUrl(d.url);
      const headers: Record<string, string> = {};
      if (req?.referer) headers.Referer = req.referer;
      if (req?.origin) headers.Origin = req.origin;
      const frameUrl =
        (d as { documentUrl?: string }).documentUrl || (d as { initiator?: string }).initiator || undefined;
      const sentCookie = req?.cookie;
      const size = totalSize(d.statusCode, contentLength, contentRange);

      // 1. External subtitle tracks (kept separately so they don't bump the video count).
      if (isSubtitleResponse(d.url, contentType)) {
        const meta = inferSubtitleMeta(d.url, contentType);
        recordSubtitle(d.tabId, {
          url: d.url,
          ext: meta.ext,
          ...(meta.lang ? { lang: meta.lang } : {}),
          ...(headers.Referer ? { referer: headers.Referer } : {}),
          ...(headers.Origin ? { origin: headers.Origin } : {}),
          frameId: d.frameId,
        });
        return;
      }

      // 2. Ambiguous / extensionless manifest candidates (e.g. text/plain, octet-stream, JSON-wrapped .mpd).
      if (
        isAmbiguousManifestCandidate({
          url: d.url,
          contentType,
          ...(contentLength ? { contentLength: Number(contentLength) } : {}),
          resourceType: d.type,
          statusCode: d.statusCode,
          ...(contentRange ? { contentRange } : {}),
        })
      ) {
        let seen = maybeSeenByTab.get(d.tabId);
        if (!seen) {
          seen = new Set();
          maybeSeenByTab.set(d.tabId, seen);
        }
        if (seen.size < MAX_MAYBE_PER_TAB && !seen.has(d.url)) {
          seen.add(d.url);
          const cleanMime = contentType?.split(';')[0]?.trim();
          // Preserve explicit .m3u8/.mpd served with generic binary/text MIME on blocked sites
          // (skip JSON/HTML switcher wrappers so they aren't blindly passed to yt-dlp).
          const isGenericMime = !cleanMime || /^(?:application|binary)\/octet-stream$|^text\/plain$|^application\/binary$/i.test(cleanMime);
          const explicitKind: 'hls' | 'dash' | undefined = isGenericMime
            ? /\.m3u8(?:[?#]|$)/i.test(d.url)
              ? 'hls'
              : /\.mpd(?:[?#]|$)/i.test(d.url)
                ? 'dash'
                : undefined
            : undefined;
          void inspectManifest(d.tabId, d.url, {
            key: mediaKey(d.url),
            url: d.url,
            ts: Date.now(),
            ...(explicitKind ? { kind: explicitKind } : {}),
            ...(cleanMime ? { mime: cleanMime } : {}),
            ...(Object.keys(headers).length ? { headers } : {}),
            ...(frameUrl ? { frameUrl } : {}),
            ...(sentCookie ? { sentCookie } : {}),
            frameId: d.frameId,
          });
        }
        return;
      }

      const cls = classifyMedia({ url: d.url, contentType, resourceType: d.type });
      if (!cls) return;

      const cleanMime = contentType?.split(';')[0]?.trim();
      const baseMeta = {
        key: mediaKey(d.url),
        url: d.url,
        ts: Date.now(),
        ...(cleanMime ? { mime: cleanMime } : {}),
        ...(qualityFromUrl(d.url) ? { quality: qualityFromUrl(d.url)! } : {}),
        ...(Object.keys(headers).length ? { headers } : {}),
        ...(frameUrl ? { frameUrl } : {}),
        ...(sentCookie ? { sentCookie } : {}),
        frameId: d.frameId,
      };

      // 3. Known HLS/DASH manifests: record immediately AND enrich metadata asynchronously.
      if (cls.kind === 'hls' || cls.kind === 'dash') {
        const item: MediaItem = {
          ...baseMeta,
          kind: cls.kind,
          streamKind: cls.streamKind,
          name: mediaName(d.url, cls.kind),
        };
        void record(d.tabId, item);
        if (!blockedFromActiveFetch(d.url, frameUrl)) {
          void inspectManifest(d.tabId, d.url, { ...baseMeta, kind: cls.kind });
        }
        return;
      }

      // 4. Ranged/MSE/JS-fetched whole files kept apart for blob player matching (MP4 head inspection).
      const sliced = /[?&](range|bytestart|byterange)=/i.test(d.url);
      if (
        d.type !== 'media' &&
        (cls.kind === 'video' || cls.kind === 'audio') &&
        !sliced &&
        size !== undefined &&
        size >= MIN_DIRECT_MEDIA_BYTES &&
        (d.statusCode === 206 || Boolean(contentRange) || cls.kind === 'audio')
      ) {
        recordRanged(d.tabId, {
          url: d.url,
          key: baseMeta.key,
          kind: cls.kind,
          mime: cleanMime ?? (cls.kind === 'audio' ? 'audio/mpeg' : 'video/mp4'),
          size,
          frameId: d.frameId,
          ...(frameUrl ? { frameUrl } : {}),
          ...(Object.keys(headers).length ? { headers } : {}),
          ...(sentCookie ? { sentCookie } : {}),
          ts: baseMeta.ts,
        });
      }

      const recordUrl =
        d.type !== 'media' && (cls.kind === 'video' || cls.kind === 'audio') ? stripByteRangeParams(d.url) : d.url;
      const item: MediaItem = {
        ...baseMeta,
        url: recordUrl,
        kind: cls.kind,
        streamKind: cls.streamKind,
        name: mediaName(recordUrl, cls.kind),
        ...(size !== undefined ? { size } : {}),
      };
      void record(d.tabId, item);
    },
    { urls: ['<all_urls>'], types: SNIFF_TYPES },
    ['responseHeaders'],
  );

  // New document in the tab → forget the previous page's media.
  api.webNavigation?.onCommitted.addListener((d) => {
    if (d.frameId !== 0) return;
    pages.set(d.tabId, pageOf(d.url));
    clearTab(d.tabId, d.url);
  });

  // A single-page app shows another view without loading a page (#230).
  api.webNavigation?.onHistoryStateUpdated?.addListener((d) => {
    if (d.frameId !== 0) return;
    const page = pageOf(d.url);
    const before = pages.get(d.tabId);
    pages.set(d.tabId, page);
    if (before !== undefined && before !== page) clearTab(d.tabId, d.url);
  });

  api.tabs.onRemoved.addListener((tabId) => {
    tabs.delete(tabId);
    rangedByTab.delete(tabId);
    subsByTab.delete(tabId);
    maybeSeenByTab.delete(tabId);
    pages.delete(tabId);
    session?.remove(keyFor(tabId)).catch(() => {});
  });
}
