/**
 * Titles for videos sent to the app (#321). On Facebook and Douyin the menu and the file showed
 * the video's ID: yt-dlp, with no title to read, names such a video "Facebook video #<id>", and
 * the tabs themselves are mostly titled just "Facebook" or "抖音-记录美好生活". The page's own
 * words (the post's text, a tab title without the site's name and counters) are used instead.
 */

import { looksHashedStem, stripSiteNameSuffix } from './media-guards';

/** "Facebook video #1234…", "douyin video #73…", "Video #…": yt-dlp's names when it found none. */
const YTDLP_PLACEHOLDER = /^(?:[\p{L}\d.-]+\s+)?(?:video|reel|clip|post)\s*#\s*[\w-]+$/iu;
/** An ID and nothing else: 1234567890123456, 7301234567890123456_n.mp4… (8 digits or more, no space). */
const BARE_ID = /^[\w.-]+$/;
/** Tab titles that name the site, not the video. */
const SITE_TITLES = new Set([
  'facebook',
  'watch',
  'reels',
  'video',
  'videos',
  'douyin',
  '抖音',
  '抖音-记录美好生活',
  '抖音精选',
  'tiktok',
  'instagram',
  'youtube',
]);
const SITE_SUFFIX = /\s+[|\-–—·]\s+(?:facebook|douyin|抖音(?:-记录美好生活)?|tiktok|instagram|youtube)\s*$/i;
const COUNTER = /^\(\d+\+?\)\s*/;

/** A title that says nothing about the video: empty, a placeholder, an ID, the site's name. */
export function isPlaceholderTitle(title: string | undefined): boolean {
  const s = (title ?? '').trim();
  if (!s) return true;
  if (YTDLP_PLACEHOLDER.test(s)) return true;
  if (BARE_ID.test(s) && (s.match(/\d/g)?.length ?? 0) >= 8) return true;
  const stem = s.replace(/\.[a-z0-9]{2,5}$/i, '');
  if (looksHashedStem(stem)) return true;
  return SITE_TITLES.has(s.toLowerCase());
}

/** A tab title or post text made fit to name a file: no "(3) " counter, no " | Facebook", one line. */
export function cleanTitle(title: string | undefined): string {
  let s = (title ?? '').replace(/\s+/g, ' ').trim();
  s = s.replace(COUNTER, '');
  for (let i = 0; i < 2 && SITE_SUFFIX.test(s); i++) s = s.replace(SITE_SUFFIX, '').trim();
  if (s.length > 150) {
    const cut = s.slice(0, 150);
    const space = cut.lastIndexOf(' ');
    s = `${(space > 80 ? cut.slice(0, space) : cut).trimEnd()}…`;
  }
  return s;
}

/** The first of `candidates` that names the video, cleaned; '' when none does. */
export function cleanTitleForPage(title: string | undefined, pageUrl: string | undefined): string {
  const base = cleanTitle(title);
  return base ? stripSiteNameSuffix(base, pageUrl) : '';
}

export function bestTitle(...candidates: Array<string | undefined>): string {
  for (const c of candidates) {
    const s = cleanTitle(c);
    if (!isPlaceholderTitle(s)) return s;
  }
  return '';
}
