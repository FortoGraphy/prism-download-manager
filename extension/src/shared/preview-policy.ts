/**
 * Site policy + response parsing rules for media previews, kept free of extension APIs so the popup
 * code and unit tests can use them. The refusal copy below is operator-visible text shown verbatim.
 */
import type { CaptureSettings } from './protocol';
import { isExcluded, locksAccount } from './rules';

/** Shown whenever previews are refused on excluded sites (`videoOptions.excludedSites`) or account-lock sites. */
export const PREVIEW_OFF = 'Prism is off on this site.';

/** Refusal decision for previews, mirroring capture's site rules: any matching URL refuses the set. */
export function previewGate(pageUrl: string | undefined, targetUrls: string[], s: CaptureSettings): { allowed: boolean; reason: string } {
  const urls = [pageUrl, ...targetUrls];
  if (locksAccount(...urls)) return { allowed: false, reason: PREVIEW_OFF };
  if (isExcluded(urls, s.excludedSites)) return { allowed: false, reason: PREVIEW_OFF };
  return { allowed: true, reason: 'previews allowed' };
}

/** Does this response advertise partial content (the audio/video slider needs it)? */
export function parseAcceptRanges(status: number, headers: Record<string, string> | undefined): boolean {
  if (status === 206) return true;
  const raw = headers ? Object.entries(headers).find(([k]) => k.toLowerCase() === 'accept-ranges')?.[1] : undefined;
  return !!raw && raw.trim().toLowerCase() === 'bytes';
}

/**
 * Seek flags from what the sniffer already observed (`sniffer.ts` records `parseAcceptRanges` per response).
 * There is deliberately **no** active probe: a ranged GET from the extension would need a CORS preflight that
 * media CDNs don't answer, and `Accept-Ranges` isn't a CORS-exposed header, so cross-origin probes can only ever
 * fail. Manifests are excluded — they are never played in the popup.
 */
export function recordedRanges(items: Array<{ key: string; url: string; kind: string; ranged?: boolean }>): Record<string, boolean> {
  const out: Record<string, boolean> = {};
  for (const m of items) {
    if (m.ranged === true && (m.kind === 'audio' || m.kind === 'video')) out[m.key] = true;
  }
  return out;
}
