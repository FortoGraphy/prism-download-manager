/**
 * The video button the user can move (#366), with its place remembered per site. Off by default
 * (`MOVABLE_KEY`): while off the button is where it always was and nothing here is read or
 * written. Kept in storage keys of their own, apart from the capture settings (the app's `hello`
 * overwrites those): a preference of this browser profile only.
 */

export const MOVABLE_KEY = 'prism.movableButton';
export const POSITIONS_KEY = 'prism.buttonPositions';

/** Sites remembered at most; the one moved longest ago goes first. */
export const MAX_SITES = 100;

/** Distance in px a moved button keeps from the viewport edges. */
export const EDGE_MARGIN = 8;

/** Gap in px between the button and the video's top edge when it sits above the video. */
export const ABOVE_GAP = 6;
/** Snap threshold (px) when dropping the button near an edge, corner, or midpoint. */
export const SNAP_PX = 12;

/** Largest distance accepted from storage; anything beyond is damaged data, not a place. */
const MAX_DISTANCE = 20_000;

/**
 * Where the button sits on its video: so many px from the nearer side and the nearer edge of the
 * area it may be in. A button moved off YouTube's own icons in the top-right corner stays there,
 * one moved to the bottom-left corner stays there, whatever the player's size (theater mode, a
 * smaller embed on the same site).
 */
export interface ButtonSpot {
  fromRight: boolean;
  x: number;
  fromBottom: boolean;
  y: number;
  /** True when the spot was explicitly snapped/dropped so reloads keep it exact. */
  exact?: boolean;
}

export interface SavedSpot extends ButtonSpot {
  /** When it was last moved (epoch ms): the oldest goes once `MAX_SITES` are kept. */
  at: number;
}

export type SavedSpots = Record<string, SavedSpot>;

export interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

/** Where a w×h button may be put: over its video, or just above its top edge. */
export interface Area {
  minX: number;
  maxX: number;
  minY: number;
  maxY: number;
}

export function areaOn(video: Box, w: number, h: number): Area {
  const maxX = video.right - w;
  const minX = Math.min(video.left, maxX);
  const minY = video.top - h - ABOVE_GAP;
  const maxY = Math.max(minY, video.bottom - h);
  return { minX, maxX, minY, maxY };
}

const clamp = (n: number, lo: number, hi: number): number => Math.min(Math.max(n, lo), hi);

/** The spot of a button put at x, y (its top-left corner, viewport px) in `area`. */
export function spotAt(x: number, y: number, area: Area): ButtonSpot {
  const px = clamp(x, area.minX, area.maxX);
  const py = clamp(y, area.minY, area.maxY);
  const left = px - area.minX;
  const right = area.maxX - px;
  const top = py - area.minY;
  const bottom = area.maxY - py;
  return { fromRight: right <= left, x: Math.round(Math.min(left, right)), fromBottom: bottom < top, y: Math.round(Math.min(top, bottom)) };
}

/** Where the button goes for `spot` in `area` (its top-left corner, viewport px). */
export function placeAt(spot: ButtonSpot, area: Area): { x: number; y: number } {
  const x = spot.fromRight ? area.maxX - spot.x : area.minX + spot.x;
  const y = spot.fromBottom ? area.maxY - spot.y : area.minY + spot.y;
  return { x: clamp(x, area.minX, area.maxX), y: clamp(y, area.minY, area.maxY) };
}

/** Keeps a w×h box inside the viewport (the margin yields when the box can't fit). */
/** Snap a dropped button spot within `SNAP_PX` of edges, corners, or the horizontal/vertical midpoint. */
export function snapSpot(spot: ButtonSpot, area: Area, snapPx = SNAP_PX): ButtonSpot {
  if (spot.exact) return spot;
  const w = Math.max(0, area.maxX - area.minX);
  const h = Math.max(0, area.maxY - area.minY);
  const x = spot.x <= snapPx ? 0 : w > 0 && Math.abs(spot.x - w / 2) <= snapPx ? Math.round(w / 2) : spot.x;
  const y = spot.y <= snapPx ? 0 : h > 0 && Math.abs(spot.y - h / 2) <= snapPx ? Math.round(h / 2) : spot.y;
  return { fromRight: spot.fromRight, x, fromBottom: spot.fromBottom, y, exact: true };
}

export function clampToViewport(x: number, y: number, w: number, h: number, vw: number, vh: number, margin = EDGE_MARGIN): { x: number; y: number } {
  const maxX = Math.max(margin, vw - w - margin);
  const maxY = Math.max(margin, vh - h - margin);
  return { x: clamp(x, margin, maxX), y: clamp(y, margin, maxY) };
}

export function sameSpot(a: ButtonSpot | null | undefined, b: ButtonSpot | null | undefined): boolean {
  return a === b || (!!a && !!b && a.fromRight === b.fromRight && a.x === b.x && a.fromBottom === b.fromBottom && a.y === b.y);
}

// ---- storage --------------------------------------------------------------------

/** A hostname as `URL` gives it; a page controls its own, so anything else (`__proto__`…) is refused. */
const HOST = /^(?:[a-z0-9-]+(?:\.[a-z0-9-]+)*|\[[0-9a-f:.]+\])$/;
const usable = (host: string): boolean => host.length <= 253 && HOST.test(host);

function spotOf(raw: unknown): SavedSpot | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const { fromRight, x, fromBottom, y, at, exact } = raw as Record<string, unknown>;
  const distance = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n) && n >= 0 && n <= MAX_DISTANCE;
  if (typeof fromRight !== 'boolean' || typeof fromBottom !== 'boolean' || !distance(x) || !distance(y)) return undefined;
  return { fromRight, x: Math.round(x), fromBottom, y: Math.round(y), ...(exact === true ? { exact: true } : {}), at: typeof at === 'number' && Number.isFinite(at) ? at : 0 };
}

/** Keeps the `MAX_SITES` moved most recently. */
function bounded(map: SavedSpots): SavedSpots {
  const hosts = Object.keys(map);
  if (hosts.length <= MAX_SITES) return map;
  const keep = hosts.sort((a, b) => map[b]!.at - map[a]!.at).slice(0, MAX_SITES);
  return Object.fromEntries(keep.map((h) => [h, map[h]!]));
}

/** Validates whatever storage returned. */
export function normalizeSpots(raw: unknown): SavedSpots {
  const out: SavedSpots = {};
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return out;
  for (const [name, value] of Object.entries(raw as Record<string, unknown>)) {
    const host = name.trim().toLowerCase();
    const spot = spotOf(value);
    if (usable(host) && spot) out[host] = spot;
  }
  return bounded(out);
}

export function spotFor(map: SavedSpots, host: string): ButtonSpot | null {
  if (!usable(host) || !Object.prototype.hasOwnProperty.call(map, host)) return null;
  const { fromRight, x, fromBottom, y } = map[host]!;
  return { fromRight, x, fromBottom, y };
}

/** Stores a finished move for `host`; the oldest site goes when there are too many. */
export function withSpot(map: SavedSpots, host: string, spot: ButtonSpot, now: number): SavedSpots {
  if (!usable(host)) return map;
  const next: SavedSpots = { ...map };
  delete next[host];
  next[host] = { ...spot, at: now };
  return bounded(next);
}

export function withoutSites(map: SavedSpots, hosts: Iterable<string>): SavedSpots {
  const next: SavedSpots = { ...map };
  for (const h of hosts) if (usable(h)) delete next[h];
  return next;
}

/**
 * The site a frame belongs to: the top-level page's hostname, so a player embedded in an iframe
 * follows the page it sits on. `ancestorOrigins` is Chromium-only; elsewhere (and for opaque
 * origins) the frame's own hostname is used.
 */
export function siteHost(loc: { hostname: string; ancestorOrigins?: ArrayLike<string> }): string {
  const origins = loc.ancestorOrigins;
  const top = origins && origins.length ? origins[origins.length - 1] : undefined;
  if (top) {
    try {
      const host = new URL(top).hostname.toLowerCase();
      if (host) return host;
    } catch {
      /* "null" for sandboxed ancestors */
    }
  }
  return loc.hostname.toLowerCase();
}
