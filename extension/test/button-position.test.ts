import { describe, expect, it } from 'vitest';
import {
  EDGE_MARGIN,
  clampToViewport,
  effectiveOffset,
  hostOfUrl,
  isRemembered,
  normalizeOffset,
  normalizePositions,
  offsetToKeepOnEnable,
  offsetFromPlacement,
  placementFromOffset,
  sameOffset,
  siteHost,
  withOffset,
  withRemember,
  withoutSites,
} from '../src/shared/button-position';

describe('saved positions', () => {
  it('validates stored data and drops entries that hold nothing', () => {
    const map = normalizePositions({
      'Example.COM': { remember: true, offset: { dx: -10.4, dy: 20.6 } },
      'off.test': { remember: false, offset: { dx: 1, dy: 2 } },
      'empty.test': { remember: false },
      'bad.test': { remember: true, offset: { dx: 'x', dy: 1 } },
      '__proto__': { remember: true },
      'huge.test': { remember: true, offset: { dx: 1e9, dy: 0 } },
    });
    expect(map['example.com']).toEqual({ remember: true, offset: { dx: -10, dy: 21 } });
    expect(map['off.test']).toEqual({ remember: false, offset: { dx: 1, dy: 2 } });
    expect(map['bad.test']).toEqual({ remember: true });
    expect(map['huge.test']).toEqual({ remember: true });
    expect(Object.keys(map).sort()).toEqual(['bad.test', 'example.com', 'huge.test', 'off.test']);
    expect(normalizePositions(null)).toEqual({});
    expect(normalizePositions('x')).toEqual({});
  });

  it('applies a stored offset only while "remember" is on for that host', () => {
    const map = normalizePositions({ 'a.test': { remember: true, offset: { dx: -5, dy: 7 } }, 'b.test': { remember: false, offset: { dx: 1, dy: 1 } } });
    expect(effectiveOffset(map, 'a.test')).toEqual({ dx: -5, dy: 7 });
    expect(effectiveOffset(map, 'b.test')).toBeNull();
    expect(effectiveOffset(map, 'c.test')).toBeNull();
    expect(effectiveOffset(map, 'constructor')).toBeNull();
    expect(effectiveOffset(map, '__proto__')).toBeNull();
  });

  it('saves a drag only for a remembered site', () => {
    const off = withRemember({}, 'a.test', false);
    expect(withOffset(off, 'a.test', { dx: 1, dy: 2 })).toBe(off);
    const on = withRemember({}, 'a.test', true);
    expect(on).toEqual({ 'a.test': { remember: true } });
    expect(withOffset(on, 'a.test', { dx: 3, dy: 4 })).toEqual({ 'a.test': { remember: true, offset: { dx: 3, dy: 4 } } });
    expect(withOffset(on, 'b.test', { dx: 3, dy: 4 })).toBe(on);
  });

  it('switching off keeps the stored offset but ignores it; with none stored the entry disappears', () => {
    const saved = withOffset(withRemember({}, 'a.test', true), 'a.test', { dx: 3, dy: 4 });
    const off = withRemember(saved, 'a.test', false);
    expect(off['a.test']).toEqual({ remember: false, offset: { dx: 3, dy: 4 } });
    expect(effectiveOffset(off, 'a.test')).toBeNull();
    expect(withRemember(off, 'a.test', true)['a.test']).toEqual({ remember: true, offset: { dx: 3, dy: 4 } });
    expect(withRemember(withRemember({}, 'b.test', true), 'b.test', false)).toEqual({});
  });

  it('removes only the chosen sites', () => {
    const map = normalizePositions({ 'a.test': { remember: true, offset: { dx: 1, dy: 1 } }, 'b.test': { remember: true, offset: { dx: 2, dy: 2 } }, 'c.test': { remember: false, offset: { dx: 3, dy: 3 } } });
    const next = withoutSites(map, new Set(['a.test', 'c.test']));
    expect(Object.keys(next)).toEqual(['b.test']);
    expect(Object.keys(map)).toHaveLength(3);
  });
});

describe('switching "remember" on after the button was moved', () => {
  const moved = { dx: -30, dy: 12 };
  const on = withRemember({}, 'a.test', true);
  it('keeps the position the button already has', () => {
    expect(offsetToKeepOnEnable(false, on, 'a.test', moved)).toEqual(moved);
  });
  it('keeps nothing when it was on already, is still off, or the button was never moved', () => {
    expect(offsetToKeepOnEnable(true, on, 'a.test', moved)).toBeNull();
    expect(offsetToKeepOnEnable(false, withRemember({}, 'a.test', false), 'a.test', moved)).toBeNull();
    expect(offsetToKeepOnEnable(false, on, 'a.test', null)).toBeNull();
    expect(offsetToKeepOnEnable(false, on, 'b.test', moved)).toBeNull();
  });
  it('replaces an older stored position, and the stored one wins only if nothing was moved', () => {
    const old = withOffset(on, 'a.test', { dx: 1, dy: 1 });
    expect(offsetToKeepOnEnable(false, old, 'a.test', moved)).toEqual(moved);
    expect(offsetToKeepOnEnable(false, old, 'a.test', null)).toBeNull();
    expect(isRemembered(old, 'a.test')).toBe(true);
  });
});

describe('site keys', () => {
  it('uses the top-level host inside an embedded frame, the own host otherwise', () => {
    expect(siteHost({ hostname: 'www.youtube-nocookie.com', ancestorOrigins: ['https://a.test', 'https://News.Example.com'] })).toBe('news.example.com');
    expect(siteHost({ hostname: 'Example.com', ancestorOrigins: [] })).toBe('example.com');
    expect(siteHost({ hostname: 'example.com' })).toBe('example.com');
    expect(siteHost({ hostname: 'inner.test', ancestorOrigins: ['null'] })).toBe('inner.test');
  });
  it('reads the host of http(s) pages only', () => {
    expect(hostOfUrl('https://WWW.YouTube.com/watch?v=1')).toBe('www.youtube.com');
    expect(hostOfUrl('chrome://extensions')).toBeUndefined();
    expect(hostOfUrl('file:///a.html')).toBeUndefined();
    expect(hostOfUrl(undefined)).toBeUndefined();
  });
});

describe('placement', () => {
  const video = { right: 800, top: 100 };
  it('round-trips an offset relative to the video corner, whatever the button width', () => {
    const o = offsetFromPlacement(500, 140, 120, video);
    expect(o).toEqual({ dx: -180, dy: 40 });
    expect(placementFromOffset(o, 120, video)).toEqual({ x: 500, y: 140 });
    // A narrower (compact) button keeps its right edge where it was.
    expect(placementFromOffset(o, 34, video)).toEqual({ x: 586, y: 140 });
  });
  it('follows the video when it moves or resizes', () => {
    const o = { dx: -50, dy: 10 };
    expect(placementFromOffset(o, 100, { right: 700, top: 20 })).toEqual({ x: 550, y: 30 });
    expect(placementFromOffset(o, 100, { right: 1200, top: 300 })).toEqual({ x: 1050, y: 310 });
  });
  it('keeps the button inside the viewport, even in a tiny one', () => {
    expect(clampToViewport(-50, -50, 100, 34, 800, 600)).toEqual({ x: EDGE_MARGIN, y: EDGE_MARGIN });
    expect(clampToViewport(5000, 5000, 100, 34, 800, 600)).toEqual({ x: 800 - 100 - EDGE_MARGIN, y: 600 - 34 - EDGE_MARGIN });
    expect(clampToViewport(300, 200, 100, 34, 800, 600)).toEqual({ x: 300, y: 200 });
    expect(clampToViewport(300, 200, 400, 34, 260, 20)).toEqual({ x: EDGE_MARGIN, y: EDGE_MARGIN });
  });
  it('compares offsets', () => {
    expect(sameOffset(null, null)).toBe(true);
    expect(sameOffset({ dx: 1, dy: 2 }, { dx: 1, dy: 2 })).toBe(true);
    expect(sameOffset({ dx: 1, dy: 2 }, null)).toBe(false);
    expect(normalizeOffset({ dx: NaN, dy: 1 })).toBeUndefined();
  });
});
