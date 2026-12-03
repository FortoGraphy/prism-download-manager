/**
 * Page-declared poster images (`<video poster>`, `og:image`, `twitter:image`) for the popup media rows.
 * Scanning is lazy: the popup asks for it once when it opens. Results persist in `storage.session` under
 * `previews:<tabId>` with the same debounced-write / cleared-on-navigation conventions as `sniffer.ts`.
 * Posters are metadata only — manifests stay unplayable, this never touches stream bytes.
 */
import { api } from '../shared/api';
import type { MediaItem } from '../shared/media';

export interface PosterHint {
  url: string;
  /** The document that declared the poster (its frame URL), when known. */
  frameUrl?: string;
  ts: number;
}

const MAX_HINTS = 32;

// ---- page side -------------------------------------------------------------------

/**
 * Runs inside the page (serialized by executeScript): must be self-contained.
 */
export function hintsInPage(): { posters: string[]; titles: string[] } {
  const posters: string[] = [];
  const titles: string[] = [];
  const seen = new Set<string>();
  const add = (raw: string | null | undefined): void => {
    if (!raw) return;
    let abs: string;
    try {
      abs = new URL(raw, document.baseURI).href;
    } catch {
      return;
    }
    if (!/^https?:/i.test(abs)) return;
    if (seen.has(abs)) return;
    seen.add(abs);
    posters.push(abs);
  };
  const meta = (name: string): string | null => document.querySelector(`meta[property="${name}"], meta[name="${name}"]`)?.getAttribute('content') ?? null;
  add(meta('og:image'));
  add(meta('twitter:image'));
  add(meta('twitter:image:src'));
  document.querySelectorAll<HTMLVideoElement>('video[poster]').forEach((v) => add(v.getAttribute('poster')));
  const t = document.title.replace(/\s+/g, ' ').trim().slice(0, 200);
  if (t) titles.push(t);
  return { posters: posters.slice(0, 12), titles };
}

// ---- matching ---------------------------------------------------------------------

const originOf = (url: string): string | null => {
  try {
    return new URL(url).origin;
  } catch {
    return null;
  }
};

const dirOf = (url: string): string => {
  try {
    const p = new URL(url).pathname;
    return p.slice(0, p.lastIndexOf('/') + 1);
  } catch {
    return '';
  }
};

/** Tier 1: same CDN origin and a shared leading directory with the stream. */
const sameCdnPoster = (hint: string, mediaUrl: string): boolean => {
  const a = originOf(hint);
  const b = originOf(mediaUrl);
  if (!a || a !== b) return false;
  const dA = dirOf(hint);
  const dB = dirOf(mediaUrl);
  if (!dA || !dB) return false;
  const max = Math.min(dA.split('/').length - 1, dB.split('/').length - 1);
  for (let i = 0; i < max; i++) {
    const segA = dA.split('/')[i];
    const segB = dB.split('/')[i];
    if (segA === segB && segA && segA.includes('.')) return true; // a file directory shared with the stream path
    if (segA !== segB) break;
  }
  return dA === dB;
};

/**
 * Map `media.key` → poster URL. Priority: same-origin+directory hint first, then any hint declared by
 * the item's own frame (`frameUrl`, e.g. an embed page declaring og:image), else no entry. Never guesses
 * across origins without a frame link, and keeps input order among equal candidates.
 */
export function matchPosters(hints: PosterHint[], media: MediaItem[]): Record<string, string> {
  const out: Record<string, string> = {};
  for (const m of media) {
    let viaFrame: string | undefined;
    for (const h of hints) {
      if (sameCdnPoster(h.url, m.url)) {
        out[m.key] = h.url;
        viaFrame = undefined;
        break;
      }
      if (!viaFrame && h.frameUrl && m.frameUrl && h.frameUrl === m.frameUrl) viaFrame = h.url;
    }
    if (out[m.key]) continue;
    if (viaFrame) out[m.key] = viaFrame;
  }
  return out;
}

// ---- tab store --------------------------------------------------------------------

const tabs = new Map<number, PosterHint[]>();
const timers = new Map<number, ReturnType<typeof setTimeout>>();
/** Lazy so the pure parts of this module stay importable outside an extension context (unit tests). */
const sessionArea = (): chrome.storage.StorageArea | undefined =>
  (api.storage as typeof api.storage & { session?: chrome.storage.StorageArea }).session;
const keyFor = (tabId: number) => `previews:${tabId}`;

function persist(tabId: number): void {
  clearTimeout(timers.get(tabId));
  timers.set(
    tabId,
    setTimeout(() => {
      timers.delete(tabId);
      const list = tabs.get(tabId) ?? [];
      const area = sessionArea();
      if (!area) return;
      (list.length ? area.set({ [keyFor(tabId)]: list }) : area.remove(keyFor(tabId))).catch(() => {});
    }, 250),
  );
}

async function loadTab(tabId: number): Promise<PosterHint[]> {
  const mem = tabs.get(tabId);
  if (mem) return mem;
  const area = sessionArea();
  if (!area) return [];
  try {
    const r = await area.get(keyFor(tabId));
    const list = (r[keyFor(tabId)] as PosterHint[] | undefined) ?? [];
    tabs.set(tabId, list);
    return list;
  } catch {
    return [];
  }
}

/** Scans every frame of the tab once and stores merged hints with their frame URLs. */
export async function scanPosters(tabId: number): Promise<PosterHint[]> {
  const found: PosterHint[] = [];
  const now = Date.now();
  try {
    const frames = (await api.webNavigation.getAllFrames({ tabId })) ?? [];
    const urlOf = new Map(frames.map((f) => [f.frameId, f.url]));
    const results = await api.scripting.executeScript({ target: { tabId, allFrames: true }, func: hintsInPage });
    for (const r of results ?? []) {
      const res = r.result as { posters: string[] } | undefined;
      if (!res) continue;
      const frameUrl = urlOf.get(r.frameId) ?? '';
      for (const p of res.posters) found.push({ url: p, ts: now, ...(frameUrl ? { frameUrl } : {}) });
    }
  } catch {
    /* scripting blocked (restricted pages): keep whatever is stored */
  }
  const prev = await loadTab(tabId);
  const seen = new Set(found.map((h) => h.url));
  const merged = [...found, ...prev.filter((h) => !seen.has(h.url))].slice(0, MAX_HINTS);
  tabs.set(tabId, merged);
  persist(tabId);
  return merged;
}

/** Stored hints for a tab (no scan). */
export async function getTabPosters(tabId: number): Promise<PosterHint[]> {
  return loadTab(tabId);
}

/** Drops a tab's hints (navigation away / tab close). */
export function clearPosterTab(tabId: number): void {
  tabs.delete(tabId);
  const area = sessionArea();
  if (area) area.remove(keyFor(tabId)).catch(() => {});
}

/** Registers cleanup for the previews key namespace, mirroring `sniffer.clearTab` conventions. */
export function initPreviews(): void {
  const dropTopFrame = (d: { tabId: number; frameId: number }): void => {
    if (d.frameId === 0) clearPosterTab(d.tabId);
  };
  api.webNavigation?.onCommitted.addListener(dropTopFrame);
  // SPA routes declare new metadata (og:image and friends): the previous view's poster is not this view's poster.
  api.webNavigation?.onHistoryStateUpdated.addListener(dropTopFrame);
  api.tabs.onRemoved.addListener((tabId) => clearPosterTab(tabId));
}
