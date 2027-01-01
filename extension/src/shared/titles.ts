/**
 * Titles for videos sent to the app (#321). On Facebook and Douyin the menu and the file showed
 * the video's ID: yt-dlp, with no title to read, names such a video "Facebook video #<id>", and
 * the tabs themselves are mostly titled just "Facebook" or "抖音-记录美好生活". The page's own
 * words (the post's text, a tab title without the site's name and counters) are used instead.
 */

/** "Facebook video #1234…", "douyin video #73…", "Video #…": yt-dlp's names when it found none. */
const YTDLP_PLACEHOLDER = /^(?:[\p{L}\d.-]+\s+)?(?:video|reel|clip|post)\s*#\s*[\w-]+$/iu;
/** An ID and nothing else: 1234567890123456, 7301234567890123456_n.mp4… (8+ consecutive digits, no space). */
const BARE_ID = /^[\w.-]+$/;
const LONG_DIGIT_RUN = /\d{8,}/;
/** Direct media tabs in Chromium set document.title to "host/path/to/file.mp4" (often without scheme). */
const URL_TITLE = /^(?:https?:\/\/)?(?:[\w-]+\.)+[a-z]{2,}(?::\d+)?(\/.*)$/i;
const MEDIA_EXT = /\.(?:mp4|m4v|webm|mkv|mov|avi|flv|ts|3gp|ogv|mp3|m4a|aac|ogg|oga|opus|flac|wav|weba|m3u8|mpd)$/i;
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

function titleFromUrl(s: string): string | undefined {
  const m = URL_TITLE.exec(s);
  if (!m?.[1]) return undefined;
  const path = m[1].replace(/[?#].*$/, '');
  const raw = path.split('/').filter(Boolean).pop();
  if (!raw) return '';
  let name = raw;
  try {
    name = decodeURIComponent(raw);
  } catch {
    // Keep the raw segment when percent-encoding is malformed.
  }
  return name.replace(MEDIA_EXT, '').trim();
}

/** A title that says nothing about the video: empty, a placeholder, an ID, the site's name. */
export function isPlaceholderTitle(title: string | undefined): boolean {
  const s = (title ?? '').trim();
  if (!s) return true;
  if (YTDLP_PLACEHOLDER.test(s)) return true;
  if (BARE_ID.test(s) && LONG_DIGIT_RUN.test(s)) return true;
  return SITE_TITLES.has(s.toLowerCase());
}

/** A tab title or post text made fit to name a file: no "(3) " counter, no " | Facebook", one line. */
export function cleanTitle(title: string | undefined): string {
  let s = (title ?? '').replace(/\s+/g, ' ').trim();
  const fromUrl = titleFromUrl(s);
  if (fromUrl !== undefined) s = fromUrl;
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
export function bestTitle(...candidates: Array<string | undefined>): string {
  for (const c of candidates) {
    const s = cleanTitle(c);
    if (!isPlaceholderTitle(s)) return s;
  }
  return '';
}
