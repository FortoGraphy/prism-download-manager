/**
 * Where the user dragged the floating video button, kept per site. Lives in its own storage key,
 * apart from the app's capture settings: those are overwritten on every `hello`, this is a local
 * preference of this browser profile.
 */

export const POSITIONS_KEY = 'prism.buttonPositions';

/** Distance in px a dragged button keeps from the viewport edges. */
export const EDGE_MARGIN = 8;

/** Largest offset accepted from storage; anything beyond is corrupt data, not a position. */
const MAX_OFFSET = 100_000;

/**
 * The button's place relative to the top-right corner of the video it belongs to, so a moved
 * button still follows its video on scroll, resize and layout changes.
 */
export interface ButtonOffset {
  dx: number;
  dy: number;
}

export interface SitePosition {
  /** "Remember position for this site". While off, a stored offset is kept but ignored. */
  remember: boolean;
  offset?: ButtonOffset;
}

export type SavedPositions = Record<string, SitePosition>;

export function normalizeOffset(raw: unknown): ButtonOffset | undefined {
  if (!raw || typeof raw !== 'object') return undefined;
  const { dx, dy } = raw as Record<string, unknown>;
  if (typeof dx !== 'number' || typeof dy !== 'number') return undefined;
  if (!Number.isFinite(dx) || !Number.isFinite(dy) || Math.abs(dx) > MAX_OFFSET || Math.abs(dy) > MAX_OFFSET) return undefined;
  return { dx: Math.round(dx), dy: Math.round(dy) };
}

export function sameOffset(a: ButtonOffset | null | undefined, b: ButtonOffset | null | undefined): boolean {
  return a === b || (!!a && !!b && a.dx === b.dx && a.dy === b.dy);
}

/** A page controls its own hostname, so keys that could touch an object's prototype are refused. */
const usable = (host: string): boolean => !!host && host !== '__proto__';
const own = (map: SavedPositions, host: string): SitePosition | undefined =>
  usable(host) && Object.prototype.hasOwnProperty.call(map, host) ? map[host] : undefined;

/** Validates whatever storage returned; entries that remember nothing and hold no offset are dropped. */
export function normalizePositions(raw: unknown): SavedPositions {
  const out: SavedPositions = {};
  if (!raw || typeof raw !== 'object') return out;
  for (const [name, value] of Object.entries(raw as Record<string, unknown>)) {
    const host = name.trim().toLowerCase();
    if (!usable(host) || !value || typeof value !== 'object') continue;
    const entry = value as Record<string, unknown>;
    const offset = normalizeOffset(entry.offset);
    const remember = entry.remember === true;
    if (!remember && !offset) continue;
    out[host] = { remember, ...(offset ? { offset } : {}) };
  }
  return out;
}

/** The offset to apply on `host`: only while "remember" is on for it. */
export function effectiveOffset(map: SavedPositions, host: string): ButtonOffset | null {
  const e = own(map, host);
  return e?.remember && e.offset ? e.offset : null;
}

export function isRemembered(map: SavedPositions, host: string): boolean {
  return !!own(map, host)?.remember;
}

/**
 * "Remember" was just switched on: the position the user had already given the button on this
 * page is stored, over an older stored one. Nothing is kept when it was on before or the button
 * was never moved.
 */
export function offsetToKeepOnEnable(wasOn: boolean, map: SavedPositions, host: string, moved: ButtonOffset | null): ButtonOffset | null {
  return !wasOn && isRemembered(map, host) && moved ? moved : null;
}

export function withRemember(map: SavedPositions, host: string, on: boolean): SavedPositions {
  if (!usable(host)) return map;
  const cur = own(map, host);
  const next = { ...map };
  if (!on && !cur?.offset) delete next[host];
  else next[host] = { ...cur, remember: on };
  return next;
}

/** Stores a finished drag. Returns `map` itself when the site isn't remembered (nothing to write). */
export function withOffset(map: SavedPositions, host: string, offset: ButtonOffset): SavedPositions {
  if (!own(map, host)?.remember) return map;
  return { ...map, [host]: { remember: true, offset } };
}

export function withoutSites(map: SavedPositions, hosts: Iterable<string>): SavedPositions {
  const next = { ...map };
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

/** Hostname of an http(s) page, undefined for anything the button can't run on. */
export function hostOfUrl(url: string | undefined): string | undefined {
  if (!url) return undefined;
  try {
    const u = new URL(url);
    return /^https?:$/.test(u.protocol) && u.hostname ? u.hostname.toLowerCase() : undefined;
  } catch {
    return undefined;
  }
}

/** Keeps a w×h box fully inside the viewport (the margin yields when the box can't fit). */
export function clampToViewport(x: number, y: number, w: number, h: number, vw: number, vh: number, margin = EDGE_MARGIN): { x: number; y: number } {
  const maxX = Math.max(margin, vw - w - margin);
  const maxY = Math.max(margin, vh - h - margin);
  return { x: Math.min(Math.max(x, margin), maxX), y: Math.min(Math.max(y, margin), maxY) };
}

/** Anchor = the video's box. The button's right edge and top edge are measured from its top-right corner. */
export function offsetFromPlacement(x: number, y: number, w: number, anchor: { right: number; top: number }): ButtonOffset {
  return { dx: Math.round(x + w - anchor.right), dy: Math.round(y - anchor.top) };
}

export function placementFromOffset(o: ButtonOffset, w: number, anchor: { right: number; top: number }): { x: number; y: number } {
  return { x: anchor.right + o.dx - w, y: anchor.top + o.dy };
}
