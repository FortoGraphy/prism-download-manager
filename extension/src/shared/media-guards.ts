/**
 * Clean-room media classification & capture guard helpers inspired by MDM's
 * real-world browser edge cases.
 */

const AD_HOST_RE = /(^|\.)(?:2mdn\.net|doubleclick\.net|googlesyndication\.com|imasdk\.googleapis\.com)$/i;
const TITLE_SEP_RE = /\s+(?:[|\-–—·•»]|::?)\s+/g;

/** True for pre-roll ad videos so they never steal the overlay Download button. */
export function adVideoUrl(videoSrc: string | undefined, pageUrl: string | undefined): boolean {
  try {
    if (pageUrl && AD_HOST_RE.test(new URL(pageUrl).hostname)) return true;
    if (!videoSrc || !/^https?:/i.test(videoSrc)) return false;
    const u = new URL(videoSrc, pageUrl || videoSrc);
    return (
      AD_HOST_RE.test(u.hostname) ||
      (u.hostname.toLowerCase() === 'redirector.gvt1.com' && u.pathname.startsWith('/videoplayback'))
    );
  } catch {
    return false;
  }
}

/**
 * True for browser-only transfers that external downloaders cannot fetch:
 * Telegram Web service-worker streams, Colab ephemeral runtime proxy URLs,
 * and WeTransfer E2E local-bartender worker transfers.
 */
export function isBrowserOnlyTransfer(...urls: Array<string | undefined>): boolean {
  return urls.some((raw) => {
    if (!raw) return false;
    try {
      const u = new URL(raw);
      const host = u.hostname.toLowerCase();
      if (host === 'web.telegram.org') return true;
      if (
        (host === 'prod.r.colab.dev' ||
          host.endsWith('.prod.r.colab.dev') ||
          /(?:^|[-.])colab\.googleusercontent\.com$/.test(host)) &&
        u.searchParams.has('colab-runtime-proxy-token')
      ) {
        return true;
      }
      if (
        (host === 'wetransfer.com' || host.endsWith('.wetransfer.com')) &&
        /^\/download\/local-bartender\/[^/]+$/.test(u.pathname)
      ) {
        return true;
      }
      return false;
    } catch {
      return false;
    }
  });
}

/** True for opaque hex/base64 hash stems that say nothing about the media's title. */
export function looksHashedStem(stem: string): boolean {
  if (stem.length < 24 || !/^[A-Za-z0-9=_-]+$/.test(stem)) return false;
  if ((stem.match(/[-_]/g) ?? []).length > 2) return false;
  const core = stem.replace(/[^A-Za-z0-9]/g, '');
  if (/^[0-9A-Fa-f]+$/.test(core)) return true;
  const letters = (core.match(/[A-Za-z]/g) ?? []).length;
  const vowels = (core.match(/[aeiou]/gi) ?? []).length;
  return letters > 0 && vowels * 4 < letters;
}

function siteToken(pageUrl: string | undefined): string {
  if (!pageUrl) return '';
  try {
    const host = new URL(pageUrl).hostname.toLowerCase();
    if (!host || host.includes(':') || /^[\d.]+$/.test(host)) return '';
    const labels = host.split('.').filter(Boolean);
    let idx = labels.length - 2;
    if (idx > 0 && labels[labels.length - 1]!.length === 2 && /^(co|com|org|net|gov|edu|ac|or|ne|go)$/.test(labels[idx]!)) {
      idx -= 1;
    }
    return (labels[Math.max(idx, 0)] ?? '').replace(/[^\p{L}\p{N}]/gu, '');
  } catch {
    return '';
  }
}

/** Strip trailing or leading site name separated by `|`, `-`, `–`, `—`, `·`, `•`, `»`, `:`, or `::`. */
export function stripSiteNameSuffix(title: string, pageUrl: string | undefined): string {
  const whole = title.trim();
  const site = siteToken(pageUrl);
  if (!site) return whole;
  const norm = (s: string) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, '');
  let rest = whole;
  const endMatch = [...rest.matchAll(TITLE_SEP_RE)].pop();
  if (endMatch && endMatch.index !== undefined) {
    const tail = rest.slice(endMatch.index + endMatch[0].length);
    if (norm(tail) === site || norm(tail.split(/\s+/)[0] ?? '') === site) {
      rest = rest.slice(0, endMatch.index).trim();
    }
  }
  const startMatch = [...rest.matchAll(TITLE_SEP_RE)][0];
  if (startMatch && startMatch.index !== undefined) {
    if (norm(rest.slice(0, startMatch.index)) === site) {
      rest = rest.slice(startMatch.index + startMatch[0].length).trim();
    }
  }
  return rest || whole;
}
