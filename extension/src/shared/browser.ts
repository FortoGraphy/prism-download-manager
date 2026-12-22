import type { BrowserName } from './protocol';

export const BROWSER_HINT_KEY = 'prism.detectedBrowser';

const VALID_BROWSERS = new Set<BrowserName>(['chrome', 'edge', 'brave', 'opera', 'vivaldi', 'chromium', 'firefox']);

const DISPLAY_NAMES: Record<BrowserName, string> = {
  chrome: 'Chrome',
  edge: 'Edge',
  brave: 'Brave',
  opera: 'Opera',
  vivaldi: 'Vivaldi',
  chromium: 'Chromium',
  firefox: 'Firefox',
};

export function normalizeBrowserName(raw: unknown): BrowserName | null {
  if (typeof raw !== 'string') return null;
  const v = raw.trim().toLowerCase() as BrowserName;
  return VALID_BROWSERS.has(v) ? v : null;
}

export function formatBrowserName(b: BrowserName): string {
  return DISPLAY_NAMES[b] ?? b;
}

export interface BrowserNavLike {
  userAgent?: string;
  userAgentData?: { brands?: Array<{ brand: string }> };
  brave?: { isBrave?: () => Promise<boolean> } | unknown;
}

/**
 * Pure browser detection safe in both MV3 service workers and Window contexts.
 *
 * Checks Brave before Google Chrome and honors a Window-confirmed `hint` (e.g. from
 * `navigator.brave.isBrave()`, which Brave does not expose on `WorkerNavigator`).
 */
export function detectBrowserFromEnv(isFirefox: boolean, nav: BrowserNavLike, hint?: BrowserName | null): BrowserName {
  if (isFirefox) return 'firefox';
  if (hint && hint !== 'chrome' && hint !== 'chromium') return hint;
  const brands = (nav.userAgentData?.brands ?? []).map((b) => b.brand.toLowerCase());
  if (brands.some((b) => b.includes('brave'))) return 'brave';
  if (nav.brave) return 'brave';
  if (brands.some((b) => b.includes('edge'))) return 'edge';
  if (brands.some((b) => b.includes('opera') || b.includes('opr'))) return 'opera';
  if (/vivaldi/i.test(nav.userAgent ?? '')) return 'vivaldi';
  if (brands.some((b) => b === 'google chrome')) return 'chrome';
  return hint ?? 'chromium';
}

/**
 * Window-context confirmation (popup / options): calls Brave's `navigator.brave.isBrave()`
 * which is reliable even when UA/brands are masked, and falls back to `detectBrowserFromEnv`.
 */
export async function detectWindowBrowser(isFirefox: boolean): Promise<BrowserName | null> {
  if (isFirefox) return 'firefox';
  const nav = navigator as Navigator & {
    userAgentData?: { brands?: Array<{ brand: string }> };
    brave?: { isBrave?: () => Promise<boolean> };
  };
  try {
    if (nav.brave && typeof nav.brave.isBrave === 'function') {
      if (await nav.brave.isBrave()) return 'brave';
    }
  } catch {
    /* ignore */
  }
  const detected = detectBrowserFromEnv(false, nav);
  return detected === 'chromium' ? null : detected;
}
