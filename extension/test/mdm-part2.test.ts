import { describe, expect, it } from 'vitest';
import { SNAP_PX, areaOn, normalizeSpots, snapSpot } from '../src/shared/button-position';
import { filterPartitionedCookies } from '../src/shared/cookies';
import { dedupeResignedLoads, isResignedReload, pickPlayedMedia } from '../src/shared/media-match';
import { isPageDark, parseCssColor } from '../src/shared/page-theme';
import { decodeEncodedWords, filenameFromContentDisposition } from '../src/shared/rules';

describe('re-signed URL dedup & played disambiguation', () => {
  it('deduplicates re-signed CDN reloads and keeps the newest', () => {
    const older = {
      url: 'https://hls-cdn1.example.com/a/v1/master.m3u8?sig=old&exp=1',
      kind: 'hls' as const,
      ts: 1000,
      duration: 60,
      height: 1080,
    };
    const newer = {
      url: 'https://hls-cdn7.example.com/a/v2/master.m3u8?sig=new&exp=2',
      kind: 'hls' as const,
      ts: 5000,
      duration: 60,
      height: 1080,
    };
    const other = {
      url: 'https://hls-cdn7.example.com/b/other/master.m3u8?sig=x',
      kind: 'hls' as const,
      ts: 6000,
      duration: 120,
      height: 720,
    };
    expect(isResignedReload(older, newer)).toBe(true);
    expect(dedupeResignedLoads([older, newer, other])).toEqual([newer, other]);
  });

  it('picks matching player media or returns several when ambiguous', () => {
    const a = { url: 'https://cdn.example/a.mp4', kind: 'video' as const, ts: 1, size: 100, duration: 30, height: 720, frameId: 0 };
    const b = { url: 'https://cdn.example/b.mp4', kind: 'video' as const, ts: 2, size: 200, duration: 30, height: 1080, frameId: 0 };
    const c = { url: 'https://cdn.example/c.mp4', kind: 'video' as const, ts: 3, size: 300, duration: 30, height: 1080, frameId: 1 };

    expect(pickPlayedMedia([a, b], { duration: 30, height: 1080 })).toEqual({ pick: b });
    expect(pickPlayedMedia([b, c], { duration: 30, height: 1080, frameId: 0 })).toEqual({ pick: b });
    expect(pickPlayedMedia([b, c], { duration: 30, height: 1080 })).toEqual({ several: 2 });
    expect(pickPlayedMedia([{ ...a, drm: true }], { duration: 30 })).toEqual({});
  });
});

describe('partitioned (CHIPS) cookie filtering', () => {
  it('keeps only cookies whose topLevelSite matches the page', () => {
    const cookies = [
      { name: 'a', value: '1', partitionKey: { topLevelSite: 'https://site.example' } },
      { name: 'b', value: '2', partitionKey: { topLevelSite: 'https://other.example' } },
      { name: 'c', value: '3' },
    ];
    expect(filterPartitionedCookies(cookies, ['https://www.site.example/watch'])).toEqual([cookies[0]]);
    expect(filterPartitionedCookies(cookies, [])).toEqual([]);
  });
});

describe('RFC 2047 encoded-word Content-Disposition decoding', () => {
  it('decodes Base64 and Quoted-Printable encoded words', () => {
    expect(decodeEncodedWords('=?UTF-8?B?Y2Fmw6kudHh0?=')).toBe('café.txt');
    expect(decodeEncodedWords('=?UTF-8?Q?my_video_=C3=A9.mp4?=')).toBe('my video é.mp4');
    expect(filenameFromContentDisposition('attachment; filename="=?UTF-8?B?Y2Fmw6kudHh0?="')).toBe('café.txt');
    expect(filenameFromContentDisposition('attachment; filename="plain.zip"')).toBe('plain.zip');
  });
});

describe('page dark/light theme detection', () => {
  it('parses colors and chooses dark vs light from declarations, backdrop, or system fallback', () => {
    expect(parseCssColor('rgb(255, 255, 255)')?.luminance).toBeGreaterThan(0.95);
    expect(parseCssColor('#111111')?.luminance).toBeLessThan(0.05);
    expect(parseCssColor('rgba(0,0,0,0)')?.a).toBe(0);

    expect(isPageDark(['light'], [{ backgroundColor: '#000' }], true)).toBe(false);
    expect(isPageDark(['dark light'], [{ backgroundColor: '#ffffff' }], true)).toBe(false);
    expect(isPageDark([], [{ backgroundColor: 'rgba(0,0,0,0)', color: '#fff' }], false)).toBe(true);
    expect(isPageDark([], [], true)).toBe(true);
  });
});

describe('button edge snapping (SNAP_PX)', () => {
  it('snaps within SNAP_PX to edges and midpoints and persists exact flag', () => {
    const area = areaOn({ left: 0, top: 0, right: 400, bottom: 300 }, 100, 30);
    expect(snapSpot({ fromRight: true, x: SNAP_PX - 2, fromBottom: false, y: 5 }, area)).toEqual({
      fromRight: true,
      x: 0,
      fromBottom: false,
      y: 0,
      exact: true,
    });
    expect(snapSpot({ fromRight: false, x: 152, fromBottom: false, y: 80 }, area)).toEqual({
      fromRight: false,
      x: 150,
      fromBottom: false,
      y: 80,
      exact: true,
    });
    const norm = normalizeSpots({ 'example.com': { fromRight: true, x: 0, fromBottom: false, y: 0, exact: true, at: 1 } });
    expect(norm['example.com']?.exact).toBe(true);
  });
});
