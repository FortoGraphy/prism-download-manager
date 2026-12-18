import { describe, expect, it } from 'vitest';
import {
  ABOVE_GAP,
  EDGE_MARGIN,
  MAX_SITES,
  areaOn,
  clampToViewport,
  normalizeSpots,
  placeAt,
  sameSpot,
  siteHost,
  spotAt,
  spotFor,
  withSpot,
  withoutSites,
} from '../src/shared/button-position';

// "Let me move the video button" (#366, PR by tousifnehal), adapted: off by default, a place kept
// per site, bounded, and the button always stays on its video.

const W = 120;
const H = 32;
const video = { left: 100, top: 200, right: 900, bottom: 650 };

describe('where a moved button may go', () => {
  it('over its video or just above it, never beside it', () => {
    expect(areaOn(video, W, H)).toEqual({ minX: 100, maxX: 780, minY: 200 - H - ABOVE_GAP, maxY: 618 });
    // A video narrower than the button: the button's right edge on the video's.
    const narrow = areaOn({ left: 10, top: 10, right: 60, bottom: 20 }, W, H);
    expect(narrow.minX).toBe(narrow.maxX);
    expect(narrow.maxY).toBeGreaterThanOrEqual(narrow.minY);
  });

  it('keeps its distance from the nearer side and edge', () => {
    const area = areaOn(video, W, H);
    // Moved 100 px left of the usual top-right place (YouTube's own icons are there).
    const offIcons = spotAt(680, area.minY, area);
    expect(offIcons).toEqual({ fromRight: true, x: 100, fromBottom: false, y: 0 });
    // Bottom-left corner.
    const corner = spotAt(100, 618, area);
    expect(corner).toEqual({ fromRight: false, x: 0, fromBottom: true, y: 0 });
    // Round trip.
    expect(placeAt(offIcons, area)).toEqual({ x: 680, y: area.minY });
    expect(placeAt(corner, area)).toEqual({ x: 100, y: 618 });
  });

  it('stays in the same corner when the player changes size (theater mode, a smaller embed)', () => {
    const offIcons = spotAt(680, 200 - H - ABOVE_GAP, areaOn(video, W, H));
    const corner = spotAt(100, 618, areaOn(video, W, H));
    const theater = areaOn({ left: 0, top: 56, right: 1600, bottom: 956 }, W, H);
    expect(placeAt(offIcons, theater)).toEqual({ x: 1600 - W - 100, y: theater.minY });
    expect(placeAt(corner, theater)).toEqual({ x: 0, y: 956 - H });
    // A player smaller than the distance: the button stays on it.
    const small = areaOn({ left: 300, top: 300, right: 460, bottom: 390 }, W, H);
    const p = placeAt(offIcons, small);
    expect(p.x).toBeGreaterThanOrEqual(small.minX);
    expect(p.x).toBeLessThanOrEqual(small.maxX);
  });

  it('pulls a drag beyond the video back onto it', () => {
    const area = areaOn(video, W, H);
    expect(placeAt(spotAt(-500, 5000, area), area)).toEqual({ x: 100, y: 618 });
    expect(placeAt(spotAt(5000, -500, area), area)).toEqual({ x: 780, y: area.minY });
  });

  it('keeps the button inside the viewport, even a tiny one', () => {
    expect(clampToViewport(-50, -50, 100, 34, 800, 600)).toEqual({ x: EDGE_MARGIN, y: EDGE_MARGIN });
    expect(clampToViewport(5000, 5000, 100, 34, 800, 600)).toEqual({ x: 800 - 100 - EDGE_MARGIN, y: 600 - 34 - EDGE_MARGIN });
    expect(clampToViewport(300, 200, 100, 34, 800, 600)).toEqual({ x: 300, y: 200 });
    expect(clampToViewport(300, 200, 400, 34, 260, 20)).toEqual({ x: EDGE_MARGIN, y: EDGE_MARGIN });
  });

  it('compares places', () => {
    const a = { fromRight: true, x: 1, fromBottom: false, y: 2 };
    expect(sameSpot(null, null)).toBe(true);
    expect(sameSpot(a, { ...a })).toBe(true);
    expect(sameSpot(a, { ...a, fromBottom: true })).toBe(false);
    expect(sameSpot(a, null)).toBe(false);
  });
});

describe('saved places', () => {
  const spot = { fromRight: true, x: 100, fromBottom: false, y: 0 };

  it('accepts only sound entries for real host names', () => {
    const map = normalizeSpots({
      'WWW.YouTube.com': { ...spot, at: 5 },
      '[::1]': { ...spot, at: 1 },
      'bad.test': { fromRight: 'yes', x: 1, fromBottom: false, y: 0 },
      'far.test': { ...spot, x: 1e9 },
      'negative.test': { ...spot, y: -3 },
      'nan.test': { ...spot, x: NaN },
      '__proto__': { ...spot },
      'constructor': { ...spot },
      'a b.test': { ...spot },
    });
    expect(Object.keys(map).sort()).toEqual(['[::1]', 'constructor', 'www.youtube.com']);
    expect(map['www.youtube.com']).toEqual({ ...spot, at: 5 });
    expect(normalizeSpots(null)).toEqual({});
    expect(normalizeSpots('x')).toEqual({});
    expect(normalizeSpots([spot])).toEqual({});
  });

  it('gives the place of a site only for its own entry', () => {
    const map = normalizeSpots({ 'a.test': { ...spot, at: 1 } });
    expect(spotFor(map, 'a.test')).toEqual(spot);
    expect(spotFor(map, 'b.test')).toBeNull();
    expect(spotFor(map, 'toString')).toBeNull();
    expect(spotFor(map, '__proto__')).toBeNull();
  });

  it('remembers at most MAX_SITES sites, dropping the one moved longest ago', () => {
    let map = {};
    for (let i = 0; i < MAX_SITES; i++) map = withSpot(map, `site${i}.test`, spot, 1000 + i);
    expect(Object.keys(map)).toHaveLength(MAX_SITES);
    // Moving the button on the oldest site again makes it the newest.
    map = withSpot(map, 'site0.test', { ...spot, x: 7 }, 5000);
    map = withSpot(map, 'new.test', spot, 6000);
    expect(Object.keys(map)).toHaveLength(MAX_SITES);
    expect(spotFor(map, 'site1.test')).toBeNull();
    expect(spotFor(map, 'site0.test')).toEqual({ ...spot, x: 7 });
    expect(spotFor(map, 'new.test')).toEqual(spot);
    // Damaged storage with too many entries is cut down when read.
    const many = Object.fromEntries(Array.from({ length: MAX_SITES + 30 }, (_, i) => [`s${i}.test`, { ...spot, at: i }]));
    const read = normalizeSpots(many);
    expect(Object.keys(read)).toHaveLength(MAX_SITES);
    expect(spotFor(read, 's0.test')).toBeNull();
    expect(spotFor(read, `s${MAX_SITES + 29}.test`)).toEqual(spot);
  });

  it('removes only the chosen sites, and refuses a page-made host name', () => {
    const map = normalizeSpots({ 'a.test': { ...spot, at: 1 }, 'b.test': { ...spot, at: 2 }, 'c.test': { ...spot, at: 3 } });
    expect(Object.keys(withoutSites(map, new Set(['a.test', 'c.test'])))).toEqual(['b.test']);
    expect(Object.keys(map)).toHaveLength(3);
    expect(withSpot(map, '__proto__', spot, 9)).toBe(map);
  });
});

describe('the site a frame belongs to', () => {
  it('is the top-level page inside an embedded player, else its own host', () => {
    expect(siteHost({ hostname: 'www.youtube-nocookie.com', ancestorOrigins: ['https://a.test', 'https://News.Example.com'] })).toBe('news.example.com');
    expect(siteHost({ hostname: 'Example.com', ancestorOrigins: [] })).toBe('example.com');
    expect(siteHost({ hostname: 'example.com' })).toBe('example.com');
    expect(siteHost({ hostname: 'inner.test', ancestorOrigins: ['null'] })).toBe('inner.test');
  });
});
