/**
 * Subtitle classification, noise filtering, language inference, and DOM+network merging (clean-room).
 */

export interface SubtitleItem {
  url: string;
  ext: string;
  lang?: string;
  label?: string;
  referer?: string;
  origin?: string;
  frameId?: number;
}

const SUB_EXT_RE = /\.(vtt|srt|ass|ssa|ttml|dfxp)$/i;
const SUB_MIME_TO_EXT: Record<string, string> = {
  'text/vtt': 'vtt',
  'application/x-subrip': 'srt',
  'text/srt': 'srt',
  'application/ttml+xml': 'ttml',
  'text/xml+ttml': 'ttml',
  'application/x-ass': 'ass',
  'text/x-ssa': 'ssa',
};

/** Filter out thumbnail/sprite/storyboard/trickplay/chapter VTTs and individual segmented caption chunks. */
const NOISE_SUB_RE =
  /(?:^|[/._-])(?:thumbs?|thumbnails?|sprites?|storyboards?|trickplay|preview|chapters?)(?:[-_.\d]|$)|(?:[-_./](?:seg|segment|chunk|frag|part)[-_.]?\d+|\/\d+)\.(?:vtt|ttml)$/i;

/** Languages that often collide with generic subtitle tokens in filenames. */
const NON_LANG_TOKENS = new Set(['sub', 'srt', 'vtt', 'ass', 'ssa', 'cc', 'hd', 'sd', 'ts', 'ad', 'ok', 'en2']);

function pathWithoutQuery(url: string): string {
  const hash = url.indexOf('#');
  const clean = hash >= 0 ? url.slice(0, hash) : url;
  const q = clean.indexOf('?');
  return q >= 0 ? clean.slice(0, q) : clean;
}

/** Whether a network response looks like a real external subtitle track. */
export function isSubtitleResponse(url: string, contentType?: string): boolean {
  if (!/^https?:\/\//i.test(url)) return false;
  const path = pathWithoutQuery(url).toLowerCase();
  // YouTube's internal timedtext API is already handled directly by yt-dlp.
  if (/(^|\.)youtube\.com\/api\/timedtext/i.test(url.replace(/^https?:\/\//i, ''))) return false;
  if (NOISE_SUB_RE.test(path)) return false;

  const mime = (contentType ?? '').split(';')[0]!.trim().toLowerCase();
  return SUB_EXT_RE.test(path) || mime in SUB_MIME_TO_EXT;
}

/** Infer subtitle file extension and optional BCP-47 language tag from URL + Content-Type. */
export function inferSubtitleMeta(url: string, contentType?: string): { ext: string; lang?: string } {
  const path = pathWithoutQuery(url).toLowerCase();
  const mime = (contentType ?? '').split(';')[0]!.trim().toLowerCase();
  const extMatch = SUB_EXT_RE.exec(path);
  const ext = (extMatch?.[1] ?? SUB_MIME_TO_EXT[mime] ?? 'vtt').toLowerCase();

  let lang: string | undefined;
  try {
    const u = new URL(url);
    for (const key of ['lang', 'language', 'srclang', 'hl', 'locale', 'cc']) {
      const val = (u.searchParams.get(key) ?? '').trim();
      if (/^[a-z]{2,3}(?:-[a-z]{2,4})?$/i.test(val)) {
        lang = val;
        break;
      }
    }
    if (!lang) {
      const base = u.pathname.split('/').pop() ?? '';
      const m = /(?:^|[._-])([a-z]{2}(?:-[a-z]{2,4})?)\.(?:vtt|srt|ass|ssa|ttml|dfxp)$/i.exec(base);
      if (m?.[1] && !NON_LANG_TOKENS.has(m[1].toLowerCase())) {
        lang = m[1];
      }
    }
  } catch {
    // Ignore malformed URLs.
  }

  return lang ? { ext, lang } : { ext };
}

/** Merge DOM `<track>` subtitles and network-sniffed subtitles (deduped by URL, capped at `limit`). */
export function mergeSubtitles(
  domSubs: SubtitleItem[],
  netSubs: SubtitleItem[],
  pageUrl?: string,
  limit = 32,
): SubtitleItem[] {
  const byUrl = new Map<string, SubtitleItem>();

  const put = (item: SubtitleItem) => {
    if (!item.url || !/^https?:\/\//i.test(item.url)) return;
    if (NOISE_SUB_RE.test(pathWithoutQuery(item.url).toLowerCase())) return;
    const prev = byUrl.get(item.url);
    const meta = inferSubtitleMeta(item.url);
    const ext = (item.ext || prev?.ext || meta.ext || 'vtt').toLowerCase().slice(0, 12);
    const lang = (item.lang || prev?.lang || meta.lang || '').trim().slice(0, 32);
    const label = (item.label || prev?.label || '').trim().slice(0, 120);
    const referer = item.referer || prev?.referer || pageUrl;
    const origin = item.origin || prev?.origin;
    byUrl.set(item.url, {
      url: item.url,
      ext,
      ...(lang ? { lang } : {}),
      ...(label ? { label } : {}),
      ...(referer ? { referer } : {}),
      ...(origin ? { origin } : {}),
      ...(item.frameId !== undefined ? { frameId: item.frameId } : {}),
    });
  };

  for (const s of domSubs) put(s);
  for (const s of netSubs) put(s);

  return [...byUrl.values()].slice(0, limit);
}
