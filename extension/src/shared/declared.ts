/**
 * Structured video metadata extracted from HTML pages (clean-room).
 * Used as a fallback when yt-dlp returns no formats or only generic results
 * on JS-heavy player pages (JSON-LD VideoObject, OpenGraph og:video, twitter:player).
 */

export interface DeclaredVideoCandidate {
  url: string;
  source: 'jsonld' | 'og' | 'twitter';
  title?: string;
  /** True when the URL looks like a direct media file or manifest rather than an embed page. */
  isDirect?: boolean;
}

const DIRECT_MEDIA_RE = /\.(mp4|m4v|webm|mkv|mov|m3u8|mpd)(?:[?#]|$)/i;

function normalizeHttpUrl(raw: string | undefined, baseUrl: string): string | undefined {
  if (!raw || typeof raw !== 'string') return undefined;
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  try {
    const u = new URL(trimmed, baseUrl);
    if (u.protocol !== 'http:' && u.protocol !== 'https:') return undefined;
    return u.href;
  } catch {
    return undefined;
  }
}

function collectJsonLdNodes(node: unknown, out: DeclaredVideoCandidate[], baseUrl: string): void {
  if (!node || typeof node !== 'object') return;
  if (Array.isArray(node)) {
    for (const item of node) collectJsonLdNodes(item, out, baseUrl);
    return;
  }
  const obj = node as Record<string, unknown>;
  const rawType = obj['@type'];
  const types = Array.isArray(rawType) ? rawType : [rawType];
  const isVideo = types.some((t) => typeof t === 'string' && /VideoObject/i.test(t));

  if (isVideo) {
    const title = typeof obj.name === 'string' && obj.name.trim() ? obj.name.trim() : undefined;
    for (const field of ['contentUrl', 'embedUrl'] as const) {
      const val = obj[field];
      const url = typeof val === 'string' ? normalizeHttpUrl(val, baseUrl) : undefined;
      if (!url) continue;
      out.push({
        url,
        source: 'jsonld',
        ...(title ? { title } : {}),
        isDirect: field === 'contentUrl' || DIRECT_MEDIA_RE.test(url),
      });
    }
  }

  if (obj['@graph']) collectJsonLdNodes(obj['@graph'], out, baseUrl);
}

/** Parse declared videos from raw structured inputs gathered by the content script. */
export function parseDeclaredVideos(
  input: {
    metaTags?: Array<{ key: string; content: string }>;
    jsonLd?: string[];
  },
  baseUrl: string,
): DeclaredVideoCandidate[] {
  const out: DeclaredVideoCandidate[] = [];
  const seen = new Set<string>();

  const push = (cand: DeclaredVideoCandidate) => {
    if (seen.has(cand.url)) return;
    seen.add(cand.url);
    out.push(cand);
  };

  for (const raw of input.jsonLd ?? []) {
    try {
      const parsed: unknown = JSON.parse(raw);
      const found: DeclaredVideoCandidate[] = [];
      collectJsonLdNodes(parsed, found, baseUrl);
      for (const c of found) push(c);
    } catch {
      // Ignore malformed JSON-LD blocks.
    }
  }

  const tags = input.metaTags ?? [];
  const ogTitle = tags.find((t) => t.key.toLowerCase() === 'og:title')?.content?.trim();

  for (const tag of tags) {
    const key = tag.key.toLowerCase();
    if (key === 'og:video' || key === 'og:video:url' || key === 'og:video:secure_url') {
      const url = normalizeHttpUrl(tag.content, baseUrl);
      if (url) {
        push({
          url,
          source: 'og',
          ...(ogTitle ? { title: ogTitle } : {}),
          isDirect: DIRECT_MEDIA_RE.test(url),
        });
      }
    } else if (key === 'twitter:player' || key === 'twitter:player:stream') {
      const url = normalizeHttpUrl(tag.content, baseUrl);
      if (url) {
        push({
          url,
          source: 'twitter',
          ...(ogTitle ? { title: ogTitle } : {}),
          isDirect: key === 'twitter:player:stream' || DIRECT_MEDIA_RE.test(url),
        });
      }
    }
  }

  return out;
}

/** Prefer direct streams first, then JSON-LD, then OpenGraph, then Twitter player. */
export function pickBestDeclared(candidates: DeclaredVideoCandidate[]): DeclaredVideoCandidate | undefined {
  if (!candidates.length) return undefined;
  const rank = (c: DeclaredVideoCandidate) =>
    (c.isDirect ? 0 : 10) + (c.source === 'jsonld' ? 0 : c.source === 'og' ? 1 : 2);
  return candidates.slice().sort((a, b) => rank(a) - rank(b))[0];
}
