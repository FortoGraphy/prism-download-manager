/**
 * The video files a page names for its player, with their qualities. Players that are built by a
 * script get them from its settings; the video element itself only ever knows the one it plays.
 */
import { qualityFromUrl, qualityHeight } from './media';

export interface PageFile {
  url: string;
  quality?: string;
}

const MAX_FILES = 60;

/** `1440p`, `720p HD`, `4K`: what a player's menu calls a quality. */
function qualityCalled(text: string): string | undefined {
  const m = /^\s*(\d{3,4})p?\b/i.exec(text);
  if (m && Number(m[1]) >= 144 && Number(m[1]) <= 4320) return `${Number(m[1])}p`;
  return /^\s*(?:4k|uhd)\b/i.test(text) ? '2160p' : undefined;
}

export function pageFiles(html: string, page: string): PageFile[] {
  const text = html.replace(/\\\//g, '/').replace(/\\u0026|&amp;/gi, '&');
  const found = new Map<string, PageFile>();
  // `video_alt_url: 'https://…/7_1440p.mp4/'` has its name in `video_alt_url_text: '1440p'`.
  const named = /(?:(["']?)([\w$]+)\1\s*[:=]\s*)?["'](https:\/\/[^\s"'<>\\]+)["']/g;
  for (const [, , key, raw] of text.matchAll(named)) {
    if (!URL.canParse(raw!, page)) continue;
    const u = new URL(raw!, page);
    if (!/\.(?:mp4|m4v|webm|mov)\/?$/i.test(u.pathname) || found.has(u.href)) continue;
    const label = key && new RegExp(`(?:^|[^\\w$])["']?${key.replace(/\$/g, '\\$')}_text["']?\\s*[:=]\\s*["']([^"']{1,40})["']`).exec(text)?.[1];
    const quality = (label && qualityCalled(label)) || qualityFromUrl(u.href);
    found.set(u.href, { url: u.href, ...(quality ? { quality } : {}) });
    if (found.size >= MAX_FILES) break;
  }
  return [...found.values()];
}

/** Those of the wanted quality first, then those that don't say, then the rest. */
export function likelyFirst(files: PageFile[], quality: string | null | undefined): PageFile[] {
  const want = qualityHeight(quality ?? undefined);
  const rank = (f: PageFile) => (want && qualityHeight(f.quality) === want ? 0 : f.quality ? 2 : 1);
  return [...files].sort((a, b) => rank(a) - rank(b));
}
