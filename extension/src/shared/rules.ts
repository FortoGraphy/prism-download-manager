import type { CaptureSettings } from './protocol';

/** Only these schemes can be handed to the app (blob:, data:, filesystem: stay in the browser). */
export function isHandoffUrl(url: string | undefined): boolean {
  return !!url && /^(https?|ftp):\/\//i.test(url);
}

/** A magnet link: never a browser download, but "Download with Prism" hands it over (#197). */
export function isMagnetUrl(url: string | undefined): boolean {
  return !!url && /^magnet:\?/i.test(url);
}

function safeUrl(u: string | undefined): URL | null {
  if (!u) return null;
  try {
    return new URL(u);
  } catch {
    return null;
  }
}

/** Last path segment of a URL, percent-decoded. */
export function filenameFromUrl(url: string): string {
  const u = safeUrl(url);
  const path = u ? u.pathname : url.split(/[?#]/)[0] ?? '';
  const last = path.split('/').filter(Boolean).pop() ?? '';
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

/** Upper-case extension without the dot (`archive.tar.gz` → `GZ`), '' if none. Accepts names, paths or URLs. */
export function fileExtension(nameOrUrl: string | undefined): string {
  if (!nameOrUrl) return '';
  let name = nameOrUrl;
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(name)) name = filenameFromUrl(name);
  name = name.split(/[\\/]/).pop() ?? '';
  const dot = name.lastIndexOf('.');
  if (dot <= 0 || dot === name.length - 1) return '';
  const ext = name.slice(dot + 1);
  return /^[a-z0-9]{1,10}$/i.test(ext) ? ext.toUpperCase() : '';
}

/** Glob (`*`, `?`) → anchored, case-insensitive RegExp. */
export function globToRegExp(glob: string): RegExp {
  const re = glob.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.');
  return new RegExp(`^${re}$`, 'i');
}

export function matchesExtension(ext: string, patterns: string[]): boolean {
  if (!ext) return false;
  return patterns.some((p) => (/[*?]/.test(p) ? globToRegExp(p).test(ext) : p.toUpperCase() === ext));
}

/** Entries ending in `/`, `-` or `*` are prefixes; others match exactly (parameters ignored). */
export function matchesMime(mime: string | undefined, list: string[]): boolean {
  if (!mime) return false;
  const m = mime.split(';')[0]!.trim().toLowerCase();
  if (!m) return false;
  return list.some((entry) => {
    const e = entry.toLowerCase();
    if (e.endsWith('*')) return m.startsWith(e.slice(0, -1));
    if (e.endsWith('/') || e.endsWith('-')) return m.startsWith(e);
    return m === e;
  });
}

/**
 * Site pattern matching.
 * - `example.com` → that host and its subdomains
 * - `*.example.com` → subdomains only (and the bare domain)
 * - anything with `://` or `/` → glob against the full URL (`https://example.com/files/*`)
 */
export function siteMatches(url: string, pattern: string): boolean {
  const p = pattern.trim().toLowerCase();
  if (!p) return false;
  if (p.includes('://') || p.includes('/')) {
    const glob = p.includes('://') ? p : `*://${p}`;
    return globToRegExp(glob.endsWith('*') ? glob : `${glob}*`).test(url);
  }
  const u = safeUrl(url);
  if (!u) return false;
  const host = u.hostname.toLowerCase();
  const bare = p.replace(/^\*\./, '');
  if (/[*?]/.test(bare)) return globToRegExp(bare).test(host);
  return host === bare || host.endsWith(`.${bare}`);
}

export function isExcluded(urls: Array<string | undefined>, patterns: string[]): boolean {
  if (!patterns.length) return false;
  return urls.some((u) => !!u && patterns.some((p) => siteMatches(u, p)));
}

/**
 * Sites that lock the account when its session is used by another client (yt-dlp, Prism's own
 * downloader) at the same moment as in the browser: Instagram and JioHotstar did, for "suspicious
 * activity". Prism never sends their cookies and never reads their manifests ahead of a download
 * (`probeStream`). yt-dlp still reads their pages, without the session, as *Add URL* does: the
 * pieces the page loads are video and sound apart and don't play on their own (#240).
 */
export const ACCOUNT_LOCK_SITES = [
  'instagram.com',
  'threads.com',
  'threads.net',
  'facebook.com',
  'fb.watch',
  'linkedin.com',
  'hotstar.com',
  'jiocinema.com',
  'netflix.com',
  'primevideo.com',
];

export const locksAccount = (...urls: Array<string | undefined>): boolean => isExcluded(urls, ACCOUNT_LOCK_SITES);

/** A page the app reads with yt-dlp: on the user's list (without cookies if it locks accounts). */
export function isVideoSite(url: string | undefined, sites: string[]): boolean {
  return !!url && sites.some((s) => siteMatches(url, s));
}

export interface CaptureCandidate {
  url: string;
  finalUrl?: string;
  filename?: string;
  mime?: string;
  /** Bytes; <= 0 or undefined = unknown. */
  fileSize?: number;
  pageUrl?: string;
  referrer?: string;
  /** HTTP method of the request when known. */
  method?: string;
}

export interface CaptureContext {
  paused: boolean;
  /** The bypass key was held on the click that started the download. */
  bypass: boolean;
}

export interface CaptureDecision {
  capture: boolean;
  reason: string;
}

/** MIME types servers use for "some file", whatever it is. */
const GENERIC_MIMES = new Set([
  'application/octet-stream',
  'binary/octet-stream',
  'application/binary',
  'application/force-download',
  'application/x-download',
  'application/download',
  'application/unknown',
]);

/** Extensions of scripts that serve files (`get.php`): not the type of the file they send. */
const SCRIPT_EXTS = new Set(['PHP', 'ASP', 'ASPX', 'JSP', 'CGI', 'PL', 'DO', 'ACTION', 'CFM', 'PY']);

/** Hold-to-capture (#191) is in effect: it turns the key around; with no key there is nothing to hold, so it stays off. */
export function holdsToCapture(s: Pick<CaptureSettings, 'holdToCapture' | 'bypassKey'>): boolean {
  return s.holdToCapture && s.bypassKey !== 'none';
}

/** Pure capture decision for a browser download. */
export function decideCapture(c: CaptureCandidate, s: CaptureSettings, ctx: CaptureContext): CaptureDecision {
  const no = (reason: string): CaptureDecision => ({ capture: false, reason });
  if (!s.captureEnabled) return no('capture disabled');
  if (ctx.paused) return no('capture paused');
  const hold = holdsToCapture(s);
  if (hold && !ctx.bypass) return no('key not held (hold to capture)');
  if (!hold && ctx.bypass) return no('bypass key held');
  const target = c.finalUrl || c.url;
  if (!isHandoffUrl(c.url) || !isHandoffUrl(target)) return no('unsupported URL scheme');
  if (c.method && c.method.toUpperCase() !== 'GET') return no(`${c.method.toUpperCase()} request`);
  if (isExcluded([c.pageUrl, c.referrer, c.url, c.finalUrl], s.excludedSites)) return no('excluded site');

  const ext = fileExtension(c.filename) || fileExtension(c.finalUrl) || fileExtension(c.url);
  const byExt = matchesExtension(ext, s.extensions);
  // A generic type (application/octet-stream…) says nothing about the file: it decides only
  // for a name without a real extension. A .blend that a server sends as octet-stream is not
  // in the list, so the browser keeps it (#137); "get.php?id=1" or "/download" still count.
  const mime = (c.mime ?? '').split(';')[0]!.trim().toLowerCase();
  const generic = GENERIC_MIMES.has(mime) && !!ext && !SCRIPT_EXTS.has(ext);
  const byMime = !generic && matchesMime(c.mime, s.mimeTypes);
  if (!byExt && !byMime) return no(`type not in capture list (${ext || '-'} / ${c.mime || '-'})`);
  if (s.minSize > 0 && c.fileSize !== undefined && c.fileSize > 0 && c.fileSize < s.minSize) {
    return no(`smaller than ${s.minSize} bytes`);
  }
  return { capture: true, reason: byExt ? `extension ${ext}` : `mime ${c.mime}` };
}

/** Filename from a Content-Disposition header (RFC 6266, incl. filename*=UTF-8''...). */
function decodeWordBytes(charset: string, kind: string, payload: string): string | null {
  try {
    let bytes: Uint8Array;
    if (kind.toUpperCase() === 'B') {
      const bin = atob(payload);
      bytes = Uint8Array.from(bin, (ch) => ch.charCodeAt(0));
    } else {
      const qp = payload.replace(/_/g, ' ');
      const out: number[] = [];
      for (let i = 0; i < qp.length; i++) {
        if (qp[i] === '=' && /^[0-9a-f]{2}$/i.test(qp.slice(i + 1, i + 3))) {
          out.push(parseInt(qp.slice(i + 1, i + 3), 16));
          i += 2;
        } else {
          out.push(qp.charCodeAt(i) & 0xff);
        }
      }
      bytes = Uint8Array.from(out);
    }
    // Strip RFC 2231 language suffix (e.g. `UTF-8*en` → `UTF-8`).
    return new TextDecoder(charset.split('*')[0]!.trim()).decode(bytes);
  } catch {
    return null;
  }
}

/** Decode RFC 2047 encoded-words (`=?UTF-8?B?...?=` / `=?UTF-8?Q?...?=`). */
export function decodeEncodedWords(value: string): string {
  const re = /=\?([^?\s]+)\?([bq])\?([^?\s]*)\?=/gi;
  let out = '';
  let at = 0;
  let matched = false;
  for (let m: RegExpExecArray | null; (m = re.exec(value)); ) {
    const decoded = decodeWordBytes(m[1]!, m[2]!, m[3]!);
    if (decoded === null) return value;
    const between = value.slice(at, m.index);
    out += matched && /^\s*$/.test(between) ? '' : between;
    out += decoded;
    at = m.index + m[0].length;
    matched = true;
  }
  return matched ? out + value.slice(at) : value;
}

export function filenameFromContentDisposition(header: string | undefined): string | undefined {
  if (!header) return undefined;
  const star = /filename\*\s*=\s*([^;]+)/i.exec(header);
  if (star) {
    const v = star[1]!.trim().replace(/^"(.*)"$/, '$1');
    const m = /^([\w-]+)'[^']*'(.*)$/.exec(v);
    try {
      return decodeURIComponent(m ? m[2]! : v);
    } catch {
      /* fall through */
    }
  }
  const plain = /filename\s*=\s*("((?:[^"\\]|\\.)*)"|[^;]+)/i.exec(header);
  if (plain) return decodeEncodedWords((plain[2] ?? plain[1]!).replace(/\\(.)/g, '$1').trim());
  return undefined;
}

export function isAttachment(header: string | undefined): boolean {
  return !!header && /^\s*attachment/i.test(header);
}

/**
 * `application/*` types Firefox shows in the tab, or hands to a viewer or installer of its own,
 * instead of saving: PDF (pdf.js), JSON, XML and scripts (its viewers), Ogg (its player), add-ons,
 * certificates, and the "unknown" types it sniffs before deciding.
 */
const SHOWN_BY_FIREFOX =
  /^application\/(?:pdf|json|xml|xhtml\+xml|javascript|ecmascript|x-javascript|x-ecmascript|ogg|x-xpinstall|http-index-format|x-unknown-content-type|unknown|x-x509-[\w.+-]+|pkix-cert|(?:x-)?pkcs7-[\w.+-]+|vnd\.mozilla\.[\w.+-]+|[\w.+-]+\+(?:json|xml))$/;

/**
 * Whether Firefox saves a page or frame response as a download rather than showing it, from its
 * headers alone (#371, #393): an attachment, or a type it has nothing to show with (`application/zip`,
 * `application/octet-stream`, `application/x-iso9660-image`, …). Anything it may show (HTML, text,
 * images, video, audio, PDF…) stays out: a download made of one anyway is caught once it exists.
 */
export function savedByFirefox(contentDisposition: string | undefined, contentType: string | undefined): boolean {
  if (isAttachment(contentDisposition)) return true;
  const mime = (contentType ?? '').split(';')[0]!.trim().toLowerCase();
  if (mime === 'binary/octet-stream') return true;
  return mime.startsWith('application/') && !SHOWN_BY_FIREFOX.test(mime);
}
