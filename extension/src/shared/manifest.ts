/**
 * Lightweight HLS and DASH manifest inspection (clean-room).
 * Used to detect disguised/extensionless manifests, filter trick-play playlists,
 * hide child variant playlists already referenced by a master, and flag DRM / live streams.
 */

export interface ManifestInfo {
  kind: 'hls' | 'dash';
  heights: number[];
  /** Duration in seconds (0 when unknown or live). */
  duration: number;
  /** True when the manifest declares DRM encryption (FairPlay, Widevine, PlayReady, SAMPLE-AES, CENC). */
  drm: boolean;
  /** True when the stream appears live/dynamic rather than VOD. */
  live: boolean;
  /** True for trick-play / I-frame-only hover preview playlists. */
  trickPlay: boolean;
  /** Normalized absolute URLs (without query/hash) of child playlists/renditions declared by a master. */
  children: string[];
}

/** MIME types commonly used for disguised or untyped manifests. */
export const AMBIGUOUS_MANIFEST_MIMES = new Set([
  '',
  'text/plain',
  'application/octet-stream',
  'binary/octet-stream',
  'application/xml',
  'text/xml',
]);

/** Max response size we are willing to fetch & inspect as a candidate manifest (2 MiB). */
export const MAX_CANDIDATE_MANIFEST_BYTES = 2 * 1024 * 1024;

/** Static/binary extensions that are never HLS/DASH manifests. */
const NON_MANIFEST_EXT_RE =
  /\.(?:js|mjs|cjs|css|json|html?|png|jpe?g|webp|gif|svg|woff2?|ttf|otf|wasm|ico|map|pdf|zip|gz|mp4|m4v|m4s|m4f|cmfv|cmfa|cmft|ts|webm|mkv|mov|mp3|m4a|aac|ogg|flac|wav)$/;

/** Strip query string and fragment for child-playlist deduplication. */
export function stripQuery(url: string): string {
  const hashIdx = url.indexOf('#');
  const noHash = hashIdx >= 0 ? url.slice(0, hashIdx) : url;
  const qIdx = noHash.indexOf('?');
  return qIdx >= 0 ? noHash.slice(0, qIdx) : noHash;
}

/** Whether a response looks like it might contain an HLS or DASH manifest body worth sniffing. */
export function isAmbiguousManifestCandidate(input: {
  url: string;
  contentType?: string;
  contentLength?: number;
  resourceType?: string;
  statusCode?: number;
  contentRange?: string;
}): boolean {
  if (input.statusCode === 206 || Boolean(input.contentRange)) {
    return false;
  }
  if (input.contentLength !== undefined && input.contentLength > MAX_CANDIDATE_MANIFEST_BYTES) {
    return false;
  }
  const mime = (input.contentType ?? '').split(';')[0]!.trim().toLowerCase();
  const path = stripQuery(input.url).toLowerCase();

  // Explicitly named .m3u8 / .mpd but served with an unexpected MIME (e.g. JSON/HTML switcher wrappers).
  if (/\.(m3u8|mpd)$/.test(path)) {
    return !/mpegurl|dash\+xml|dash\.mpd/.test(mime);
  }

  // Extensionless manifest served by player XHR/fetch with generic text/xml/binary MIME.
  if (input.resourceType !== 'xmlhttprequest' && input.resourceType !== 'fetch' && input.resourceType !== 'other') {
    return false;
  }
  if (!AMBIGUOUS_MANIFEST_MIMES.has(mime)) return false;
  if (NON_MANIFEST_EXT_RE.test(path)) return false;

  // Avoid fetching random API/text responses: require manifest- or playback-like URL hints.
  return /(?:manifest|playlist|master|index|stream|hls|dash|m3u8|mpd|video|playback|play|media|chunk|clip|vod|live)(?:[/._?&=-]|$)/i.test(
    input.url,
  );
}

/** Parse comma-separated HLS attribute list (`KEY=value,KEY="value"`). */
export function parseHlsAttributes(raw: string): Record<string, string> {
  const attrs: Record<string, string> = {};
  for (const match of raw.matchAll(/([A-Z0-9-]+)=("([^"]*)"|([^,]*))/g)) {
    const key = match[1];
    if (!key) continue;
    attrs[key] = match[3] ?? match[4] ?? '';
  }
  return attrs;
}

function isHlsDrmKey(attrs: Record<string, string>): boolean {
  const method = (attrs.METHOD ?? '').toUpperCase();
  if (!method || method === 'NONE') return false;
  if (method.startsWith('SAMPLE-AES')) return true;
  const keyFormat = attrs.KEYFORMAT?.toLowerCase();
  return keyFormat !== undefined && keyFormat !== 'identity';
}

function resolveChild(uri: string, baseUrl: string): string | undefined {
  try {
    return stripQuery(new URL(uri, baseUrl).href);
  } catch {
    return undefined;
  }
}

/** Parse an HLS playlist (`#EXTM3U`). Returns null when `text` is not HLS. */
export function parseHlsManifest(text: string, baseUrl: string): ManifestInfo | null {
  const cleaned = text.replace(/^\uFEFF/, '');
  const lines = cleaned.split(/\r?\n/).map((l) => l.trim());
  const firstNonEmpty = lines.find((l) => l.length > 0);
  if (!firstNonEmpty || !firstNonEmpty.startsWith('#EXTM3U')) return null;

  const heights = new Set<number>();
  const children = new Set<string>();
  let duration = 0;
  let drm = false;
  let live = true;
  let trickPlay = false;

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]!;
    if (!line.startsWith('#')) continue;

    if (line.startsWith('#EXT-X-I-FRAMES-ONLY')) {
      trickPlay = true;
    } else if (line.startsWith('#EXT-X-STREAM-INF:')) {
      const attrs = parseHlsAttributes(line.slice('#EXT-X-STREAM-INF:'.length));
      const resMatch = /x(\d+)$/i.exec(attrs.RESOLUTION ?? '');
      if (resMatch) {
        const h = Number(resMatch[1]);
        if (h > 0) heights.add(h);
      }
      for (let j = i + 1; j < lines.length; j++) {
        const next = lines[j]!;
        if (!next || next.startsWith('#')) continue;
        const child = resolveChild(next, baseUrl);
        if (child) children.add(child);
        break;
      }
    } else if (line.startsWith('#EXT-X-MEDIA:') || line.startsWith('#EXT-X-I-FRAME-STREAM-INF:')) {
      const colon = line.indexOf(':');
      const attrs = parseHlsAttributes(colon >= 0 ? line.slice(colon + 1) : '');
      if (attrs.URI) {
        const child = resolveChild(attrs.URI, baseUrl);
        if (child) children.add(child);
      }
    } else if (line.startsWith('#EXT-X-KEY:') || line.startsWith('#EXT-X-SESSION-KEY:')) {
      const colon = line.indexOf(':');
      const attrs = parseHlsAttributes(colon >= 0 ? line.slice(colon + 1) : '');
      if (isHlsDrmKey(attrs)) drm = true;
    } else if (line.startsWith('#EXTINF:')) {
      const sec = parseFloat(line.slice('#EXTINF:'.length));
      if (Number.isFinite(sec) && sec > 0) duration += sec;
    } else if (line.startsWith('#EXT-X-ENDLIST') || /^#EXT-X-PLAYLIST-TYPE:\s*VOD\b/i.test(line)) {
      live = false;
    }
  }

  // Master playlists don't carry #EXT-X-ENDLIST; their child variants do.
  if (children.size > 0) live = false;

  return {
    kind: 'hls',
    heights: [...heights].sort((a, b) => b - a),
    duration: Math.round(duration),
    drm,
    live,
    trickPlay,
    children: [...children],
  };
}

/** Parse an ISO 8601 duration such as `PT1H2M3.5S` into seconds. */
export function parseIsoDuration(raw: string | undefined): number {
  if (!raw) return 0;
  const m = /P(?:(\d+)D)?(?:T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?)?/i.exec(raw);
  if (!m) return 0;
  const days = Number(m[1] ?? 0);
  const hours = Number(m[2] ?? 0);
  const minutes = Number(m[3] ?? 0);
  const seconds = Number(m[4] ?? 0);
  const total = days * 86400 + hours * 3600 + minutes * 60 + seconds;
  return Number.isFinite(total) ? Math.round(total) : 0;
}

function xmlAttr(tag: string, name: string): string | undefined {
  const re = new RegExp(`\\s${name}\\s*=\\s*["']([^"']*)["']`, 'i');
  return re.exec(tag)?.[1];
}

/** Parse a DASH MPD document via regex (safe in service workers without DOMParser). */
export function parseDashManifest(text: string): ManifestInfo | null {
  const cleaned = text.replace(/^\uFEFF/, '');
  const mpdMatch = /<(?:\w+:)?MPD\b[^>]*>/i.exec(cleaned);
  if (!mpdMatch) return null;

  const mpdTag = mpdMatch[0];
  const heights = new Set<number>();
  for (const tagMatch of cleaned.matchAll(/<(?:\w+:)?(?:Representation|AdaptationSet)\b[^>]*>/gi)) {
    const h = Number(xmlAttr(tagMatch[0], 'height'));
    if (Number.isFinite(h) && h > 0) heights.add(h);
  }

  return {
    kind: 'dash',
    heights: [...heights].sort((a, b) => b - a),
    duration: parseIsoDuration(xmlAttr(mpdTag, 'mediaPresentationDuration')),
    drm: /<(?:\w+:)?ContentProtection\b/i.test(cleaned),
    live: (xmlAttr(mpdTag, 'type') ?? '').toLowerCase() === 'dynamic',
    trickPlay: false,
    children: [],
  };
}

/** Inspect arbitrary response text and detect whether it is an HLS or DASH manifest. */
export function parseManifestBody(text: string, baseUrl: string): ManifestInfo | null {
  return parseHlsManifest(text, baseUrl) ?? parseDashManifest(text);
}
