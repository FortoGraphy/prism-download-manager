/**
 * Preview orchestration for the popup media section.
 *
 * Invariants enforced here:
 * - Zero cookies: nothing in this file reads stored cookies or attaches a Cookie header to any preview
 *   request. Only Referrer/Origin values the sniffer already recorded (`sniffer.ts`) are replayed, on
 *   non-excluded domains only.
 * - Named refusal: pages/assets covered by user-excluded sites (`videoOptions.excludedSites`) or the
 *   account-lock list are refused with the exact copy `PREVIEW_OFF`; no tiles, posters, scans, header
 *   rules, plays or clicks happen for them.
 * - Lazy work only: scanning runs when the popup asks; nothing observes pages in the background for
 *   preview purposes beyond the sniffer that already exists for downloads.
 * - Byte-range knowledge comes from sniffed responses (`parseAcceptRanges` in `sniffer.ts`). There is no
 *   active Range probe: a custom-header ranged GET from an extension origin forces a CORS preflight media
 *   CDNs don't answer, and `Accept-Ranges` isn't CORS-exposed — observation is the only path that works.
 *
 * Site policy and response parsing live in `shared/preview-policy.ts` so the pure decisions stay
 * unit-testable without extension globals; API-bound modules load on demand.
 */
import { api } from '../shared/api';
import { visibleMedia } from '../shared/media';
import { normalizeTiles } from '../shared/media-preview';
import { PREVIEW_OFF, parseAcceptRanges, previewGate, recordedRanges } from '../shared/preview-policy';
import type { TabPreviews } from '../shared/preview-types';
import { ensurePreviewHeader } from './preview-headers';

export { PREVIEW_OFF, parseAcceptRanges, previewGate };
export type { TabPreviews };

// The declarativeNetRequest teardown seam; preview code clears rules at worker start / popup close.
let clearHeaderRules: (() => Promise<void>) | undefined;
export function configurePreviewHeaderCleanup(fn: () => Promise<void>): void {
  clearHeaderRules = fn;
}
export async function runPreviewTeardown(): Promise<void> {
  await clearHeaderRules?.();
}

/** Range support observed so far for one row (the popup polls this while its own preview streams). */
export async function observedRange(tabId: number, key: string): Promise<boolean> {
  const { getTabMedia } = await import('./sniffer');
  const item = (await getTabMedia(tabId)).find((m) => m.key === key);
  return !!item?.ranged;
}

/** Header rule for exactly one row's stream, created when that row's preview starts. */
export async function ensureStreamRule(tabId: number, key: string): Promise<number> {
  const { getTabMedia } = await import('./sniffer');
  const item = (await getTabMedia(tabId)).find((m) => m.key === key);
  if (!item) return 0;
  return ensurePreviewHeader(tabId, item.url, item.headers);
}

/** One lazy scan for the popup: tiles + posters + observed range flags, gated by site policy. */
export async function scanForPopup(tabId: number): Promise<TabPreviews> {
  const [{ getState }, { collectFromTab }, { getTabMedia }, { matchPosters, scanPosters }, { loadPreviewPrefs }] = await Promise.all([
    import('./state'),
    import('./collect'),
    import('./sniffer'),
    import('./posters'),
    import('../shared/preview-prefs'),
  ]);
  const [state, prefs] = await Promise.all([getState(), loadPreviewPrefs()]);
  const media = visibleMedia(await getTabMedia(tabId));
  const ranges = recordedRanges(media);
  let pageUrl: string | undefined;
  try {
    pageUrl = (await api.tabs.get(tabId)).url;
  } catch {
    pageUrl = undefined;
  }

  const gateOff = (reason: string): TabPreviews => ({ images: [], posters: {}, ranges, offSite: reason });
  const firstGate = previewGate(pageUrl, [], state.settings);
  if (!firstGate.allowed) return gateOff(firstGate.reason);

  // Users who turned the images band off don't pay for a DOM image scan on every popup open.
  let images: ReturnType<typeof normalizeTiles> = [];
  if (prefs.showImages) {
    try {
      images = normalizeTiles((await collectFromTab(tabId, 'images')).items);
    } catch {
      images = [];
    }
  }
  const posters = matchPosters(await scanPosters(tabId), media);

  const assetUrls = [...images.map((t) => t.url), ...Object.values(posters), ...media.map((m) => m.url)];
  const finalGate = previewGate(pageUrl, assetUrls, state.settings);
  if (!finalGate.allowed) return gateOff(finalGate.reason);

  // Referer-bound streams get their header rule when that row's preview starts (`ensureStreamRule`), not
  // here: rules are browser-global and an eager per-scan set would touch unrelated tabs.
  return { images, posters, ranges };
}
