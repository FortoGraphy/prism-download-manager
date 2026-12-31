/**
 * Chromium declarativeNetRequest session rule for capturing inline media
 * (PDF, MP3, MP4, etc.) that the browser would normally open in a tab instead
 * of firing a download (clean-room).
 *
 * Guarded to Chromium >= 128 because Chromium 123–127 accept `responseHeaders`
 * conditions in session rules while silently ignoring them (breaking every page load).
 */

import { IS_FIREFOX, api } from '../shared/api';
import { ACCOUNT_LOCK_SITES, matchesExtension } from '../shared/rules';
import { normalizeHost, type StoredState } from '../shared/settings';

const INLINE_MEDIA_RULE_ID = 1;
const DRIVE_PRINT_ALLOW_RULE_ID = 2;
const MIN_CHROMIUM_HEADER_CONDITIONS = 128;

/** Google Drive's inline PDF print viewer must stay inside the viewer. */
const DRIVE_PRINT_PDF_RE = '^https?://doc-[a-z0-9-]+[.-]apps-viewer\\.googleusercontent\\.com(:[0-9]+)?/viewer/secure/pdf/';

const INLINE_EXTENSION_MIMES: Record<string, string[]> = {
  PDF: ['application/pdf'],
  MP3: ['audio/mpeg', 'audio/mp3'],
  MP4: ['video/mp4'],
  M4A: ['audio/mp4', 'audio/x-m4a'],
  M4V: ['video/x-m4v'],
  OGG: ['audio/ogg'],
  OGV: ['video/ogg'],
  WAV: ['audio/wav', 'audio/x-wav', 'audio/wave'],
  AAC: ['audio/aac'],
  MOV: ['video/quicktime'],
  FLAC: ['audio/flac', 'audio/x-flac'],
  OPUS: ['audio/opus'],
  WEBM: ['video/webm'],
  MKV: ['video/x-matroska'],
  AVI: ['video/x-msvideo', 'video/avi'],
  WMV: ['video/x-ms-wmv'],
  WMA: ['audio/x-ms-wma'],
  TIF: ['image/tiff'],
  TIFF: ['image/tiff'],
};

/** Extract the Chromium major version from userAgentData or User-Agent (0 if unknown). */
export function chromiumMajor(nav: { userAgentData?: { brands?: Array<{ brand: string; version: string }> }; userAgent?: string } = globalThis.navigator ?? {}): number {
  const brand = nav.userAgentData?.brands?.find((b) => b.brand === 'Chromium');
  const fromBrand = brand ? parseInt(brand.version, 10) : 0;
  if (Number.isFinite(fromBrand) && fromBrand > 0) return fromBrand;
  const m = /\bChrom(?:e|ium)\/(\d+)\./.exec(nav.userAgent ?? '');
  return m ? parseInt(m[1]!, 10) || 0 : 0;
}

/** MIME prefixes to rewrite to `Content-Disposition: attachment` for the given state. */
export function inlineMediaMimesFor(
  state: Pick<StoredState, 'captureInlineMedia' | 'paused' | 'settings'>,
  major = chromiumMajor(),
): string[] {
  if (!state.captureInlineMedia || state.paused || !state.settings.captureEnabled) return [];
  if (major < MIN_CHROMIUM_HEADER_CONDITIONS) return [];
  const out = new Set<string>();
  for (const [ext, mimes] of Object.entries(INLINE_EXTENSION_MIMES)) {
    if (matchesExtension(ext, state.settings.extensions)) {
      for (const m of mimes) out.add(m);
    }
  }
  return [...out];
}

/** Host domains excluded from inline capture (excludedSites, pausedSites, and account-locking sites). */
export function inlineExcludedHosts(state: Pick<StoredState, 'pausedSites' | 'settings'>): string[] {
  const out = new Set<string>();
  for (const raw of [...state.settings.excludedSites, ...state.pausedSites, ...ACCOUNT_LOCK_SITES]) {
    if (raw.includes('/')) continue; // path patterns can't be represented as requestDomains
    const host = normalizeHost(raw);
    if (host && !host.includes('*')) out.add(host);
  }
  return [...out];
}

/** Build the Chromium session rule set (exposed for unit tests). */
export function buildInlineMediaRules(state: StoredState, major = chromiumMajor()): chrome.declarativeNetRequest.Rule[] {
  const mimes = inlineMediaMimesFor(state, major);
  if (!mimes.length) return [];
  const excludedHosts = inlineExcludedHosts(state);
  const modifyRule = {
    id: INLINE_MEDIA_RULE_ID,
    priority: 1,
    action: {
      type: 'modifyHeaders' as chrome.declarativeNetRequest.RuleActionType,
      responseHeaders: [
        {
          header: 'content-disposition',
          operation: 'set' as chrome.declarativeNetRequest.HeaderOperation,
          value: 'attachment',
        },
      ],
    },
    condition: {
      resourceTypes: ['main_frame', 'sub_frame'] as chrome.declarativeNetRequest.ResourceType[],
      responseHeaders: [{ header: 'content-type', values: mimes.map((m) => `${m}*`) }],
      excludedResponseHeaders: [{ header: 'content-disposition', values: ['attachment*'] }],
      ...(excludedHosts.length ? { excludedRequestDomains: excludedHosts, excludedInitiatorDomains: excludedHosts } : {}),
    },
  } as unknown as chrome.declarativeNetRequest.Rule;

  const allowDriveRule = {
    id: DRIVE_PRINT_ALLOW_RULE_ID,
    priority: 2,
    action: { type: 'allow' as chrome.declarativeNetRequest.RuleActionType },
    condition: {
      resourceTypes: ['main_frame', 'sub_frame'] as chrome.declarativeNetRequest.ResourceType[],
      regexFilter: DRIVE_PRINT_PDF_RE,
    },
  } as unknown as chrome.declarativeNetRequest.Rule;

  return [modifyRule, allowDriveRule];
}

/** Synchronize Chromium session DNR rules with current extension state (no-op on Firefox). */
export async function syncInlineMediaRule(state: StoredState): Promise<void> {
  if (IS_FIREFOX) return;
  const dnr = (api as unknown as { declarativeNetRequest?: typeof chrome.declarativeNetRequest }).declarativeNetRequest;
  if (!dnr?.updateSessionRules || !dnr?.getSessionRules) return;
  try {
    const existing = await dnr.getSessionRules();
    const removeRuleIds = existing.map((r) => r.id).filter((id) => id >= INLINE_MEDIA_RULE_ID);
    const addRules = buildInlineMediaRules(state);
    await dnr.updateSessionRules({ removeRuleIds, addRules });
  } catch (e) {
    console.debug('[prism] inline DNR rule update skipped:', e);
  }
}
