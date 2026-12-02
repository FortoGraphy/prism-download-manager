/**
 * Preview orchestration for the popup media section.
 *
 * Invariants enforced here:
 * - Zero cookies: nothing in this file reads stored cookies or attaches a Cookie header to any
 *   preview request. Only Referrer/Origin values the sniffer already recorded (`sniffer.ts`) are
 *   replayed, and only by user-initiated preview actions on non-excluded domains.
 * - Named refusal: pages/assets covered by user-excluded sites (`videoOptions.excludedSites`) or the
 *   account-lock list are refused with the exact copy `PREVIEW_OFF`, and no tiles, posters, scans,
 *   header rules, plays or clicks happen for them.
 * - Lazy work only: scanning runs when the popup asks (`scanPreviews`), never as a page observer.
 *
 * Site policy and response parsing live in `shared/preview-policy.ts` (re-exported below) so the pure
 * decision stays unit-testable without extension globals; API-bound modules load on demand.
 */
import { type MediaItem, visibleMedia } from '../shared/media';
import type { ImageTile } from '../shared/media-preview';
import { normalizeTiles } from '../shared/media-preview';
import { PREVIEW_OFF, parseAcceptRanges, previewGate } from '../shared/preview-policy';
import { ensurePreviewHeader } from './preview-headers';

export { PREVIEW_OFF, parseAcceptRanges, previewGate };

export interface TabPreviews {
  images: ImageTile[];
  /** media.key → poster URL declared by the page. */
  posters: Record<string, string>;
  /** Populated when the tab is refused; carries `PREVIEW_OFF`. */
  offSite?: string;
  /** media.key → the asset advertised HTTP Range support (seek enabled). */
  ranges: Record<string, boolean>;
  /** media.key → live header-rule id for streams whose player sent a Referer; absent key = plain load. */
  headerRules: Record<string, number>;
}

const RANGES_KEY = (tabId: number) => `ranges:${tabId}`;

// The declarativeNetRequest teardown seam Task 6 fills in; preview code clears rules at worker start / popup close.
let clearHeaderRules: (() => Promise<void>) | undefined;
export function configurePreviewHeaderCleanup(fn: () => Promise<void>): void {
  clearHeaderRules = fn;
}
export async function runPreviewTeardown(): Promise<void> {
  await clearHeaderRules?.();
}

async function loadRanges(tabId: number): Promise<Record<string, boolean>> {
  try {
    const r = await chrome.storage.session.get(RANGES_KEY(tabId));
    return (r[RANGES_KEY(tabId)] as Record<string, boolean> | undefined) ?? {};
  } catch {
    return {};
  }
}

/** Record a probed result so later scans can enable seek on that row. */
export async function rememberRange(tabId: number, key: string, ok: boolean): Promise<void> {
  const cur = await loadRanges(tabId);
  cur[key] = ok;
  try {
    await chrome.storage.session.set({ [RANGES_KEY(tabId)]: cur });
  } catch {
    /* best effort */
  }
}

/** One lazy scan for the popup: tiles + posters + range flags + header rules, gated by site policy. */
export async function scanForPopup(tabId: number): Promise<TabPreviews> {
  const [{ getState }, { collectFromTab }, { getTabMedia }, { matchPosters, scanPosters }] = await Promise.all([
    import('./state'),
    import('./collect'),
    import('./sniffer'),
    import('./posters'),
  ]);
  const state = await getState();
  const media = visibleMedia(await getTabMedia(tabId));
  const ranges = await loadRanges(tabId);
  let pageUrl: string | undefined;
  try {
    pageUrl = (await chrome.tabs.get(tabId)).url;
  } catch {
    pageUrl = undefined;
  }

  const gateOff = (reason: string): TabPreviews => ({ images: [], posters: {}, headerRules: {}, ranges, offSite: reason });
  const firstGate = previewGate(pageUrl, [], state.settings);
  if (!firstGate.allowed) return gateOff(firstGate.reason);

  let images: ImageTile[] = [];
  try {
    images = normalizeTiles((await collectFromTab(tabId, 'images')).items);
  } catch {
    images = [];
  }
  const posters = matchPosters(await scanPosters(tabId), media);

  const assetUrls = [...images.map((t) => t.url), ...Object.values(posters), ...media.map((m) => m.url)];
  const finalGate = previewGate(pageUrl, assetUrls, state.settings);
  if (!finalGate.allowed) return gateOff(finalGate.reason);

  // Streams whose player sent a Referer/Origin need it replayed in the popup's own loads. Rules live
  // until popup unload (`previewsGone`) or tab close; nothing is persisted about them.
  const headerRules: Record<string, number> = {};
  for (const m of media) {
    const id = await ensurePreviewHeader(tabId, m.url, m.headers);
    if (id > 0) headerRules[m.key] = id;
  }

  return { images, posters, ranges, headerRules };
}
