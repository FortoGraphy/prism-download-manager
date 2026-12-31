/**
 * Clean-room re-signed URL deduplication and ambiguous-stream disambiguation.
 */

const SIGNATURE_PARAMS = new Set([
  'sig',
  'signature',
  'token',
  'auth',
  'auth_key',
  'expires',
  'expire',
  'exp',
  'policy',
  'key-pair-id',
  'hdnts',
  'hdnea',
  'hmac',
  'hash',
  'se',
  'sp',
  'sr',
  'st',
  'sv',
  'md5',
  '_',
  'ts',
]);

export interface ResignedCandidate {
  url: string;
  kind: 'hls' | 'dash' | 'video' | 'audio' | 'segment';
  ts: number;
  size?: number;
  duration?: number;
  height?: number;
  live?: boolean;
  drm?: boolean;
  frameId?: number;
}

function baseSite(hostname: string): string {
  const h = hostname.toLowerCase();
  if (/^[\d.]+$/.test(h) || h.includes(':')) return h;
  const labels = h.split('.');
  return labels.length < 3 ? h : labels.slice(1).join('.');
}

function unsignedQuery(u: URL): string {
  return [...u.searchParams]
    .filter(([k]) => !SIGNATURE_PARAMS.has(k.toLowerCase()) && !/^x-(amz|goog)-/i.test(k))
    .map(([k, v]) => `${k}=${v}`)
    .sort()
    .join('&');
}

/**
 * True when `newer` looks like the same media item reloaded with a refreshed
 * CDN edge or signature token (same site suffix, trailing filename, at most 1
 * changed directory segment, same unsigned query params, same size/duration/height).
 */
export function isResignedReload(older: ResignedCandidate, newer: ResignedCandidate): boolean {
  if (older.kind !== newer.kind || newer.ts <= older.ts) return false;
  if (Boolean(older.live) !== Boolean(newer.live)) return false;
  const isStream = older.kind === 'hls' || older.kind === 'dash';
  if (older.duration && newer.duration && Math.abs(older.duration - newer.duration) > 0.05) return false;
  if (older.height && newer.height && older.height !== newer.height) return false;
  if (!isStream && older.size !== undefined && newer.size !== undefined && older.size !== newer.size) return false;
  if (!isStream && (older.size === undefined || newer.size === undefined) && !(older.duration && newer.duration)) {
    return false;
  }
  let ua: URL;
  let ub: URL;
  try {
    ua = new URL(older.url);
    ub = new URL(newer.url);
  } catch {
    return false;
  }
  if (ua.protocol !== ub.protocol || ua.port !== ub.port || baseSite(ua.hostname) !== baseSite(ub.hostname)) {
    return false;
  }
  const pa = ua.pathname.split('/').filter(Boolean);
  const pb = ub.pathname.split('/').filter(Boolean);
  if (!pa.length || pa.length !== pb.length || pa[pa.length - 1] !== pb[pb.length - 1]) return false;
  let diffDirs = 0;
  for (let i = 0; i < pa.length - 1; i++) {
    if (pa[i] !== pb[i]) diffDirs += 1;
    if (diffDirs > 1) return false;
  }
  return unsignedQuery(ua) === unsignedQuery(ub);
}

/** Drop older re-signed loads of the same media item, preserving the newest one. */
export function dedupeResignedLoads<T extends ResignedCandidate>(items: T[]): T[] {
  return items.filter((item) => !items.some((other) => other !== item && isResignedReload(item, other)));
}

export interface PlayedChoiceResult<T> {
  pick?: T;
  several?: number;
}

/**
 * Pick the single candidate matching a hovered player, or report `{ several }`
 * when more than one fits and guessing could download the wrong video.
 */
export function pickPlayedMedia<T extends ResignedCandidate>(
  candidates: T[],
  player: { duration?: number; height?: number; live?: boolean; isAudio?: boolean; frameId?: number },
): PlayedChoiceResult<T> {
  const fitKind = (c: T) => {
    if (c.drm) return false;
    if (player.isAudio) return c.kind === 'audio';
    return c.kind !== 'audio' && c.kind !== 'segment';
  };
  const fitLen = (c: T): 'yes' | 'no' | '' => {
    if (player.live || c.live) return player.live && c.live ? 'yes' : player.live && !c.duration ? '' : 'no';
    if (!c.duration || !player.duration) return '';
    return Math.abs(c.duration - player.duration) <= Math.max(1, player.duration * 0.03) ? 'yes' : 'no';
  };
  const narrow = (list: T[]): T | null => {
    const streams = list.filter((c) => c.kind === 'hls' || c.kind === 'dash');
    const pool = streams.length ? streams : list;
    if (pool.length === 1) return pool[0]!;
    if (player.frameId !== undefined) {
      const sameFrame = pool.filter((c) => c.frameId === player.frameId);
      if (sameFrame.length === 1) return sameFrame[0]!;
    }
    if (player.height) {
      const tall = pool.filter((c) => c.height && c.height === player.height);
      if (tall.length === 1) return tall[0]!;
    }
    return null;
  };
  const ok = dedupeResignedLoads(candidates.filter(fitKind));
  const sure = ok.filter((c) => fitLen(c) === 'yes');
  if (sure.length) {
    const one = narrow(sure);
    return one ? { pick: one } : { several: sure.length };
  }
  const unsure = ok.filter((c) => fitLen(c) === '');
  if (unsure.length === 1) return { pick: unsure[0]! };
  if (unsure.length > 1) {
    const one = narrow(unsure);
    return one ? { pick: one } : { several: unsure.length };
  }
  return {};
}
