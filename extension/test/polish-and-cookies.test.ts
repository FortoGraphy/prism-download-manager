import { describe, expect, it } from 'vitest';
import { VIDEO_BUTTON_CSS } from '../src/content/styles';
import { filterPartitionedCookies } from '../src/shared/cookies';
import { type MediaItem, addMedia, mediaKey, stripByteRangeParams } from '../src/shared/media';

describe('draggable grip styling', () => {
  it('integrates the grip seamlessly with the pill without shadows or filters', () => {
    expect(VIDEO_BUTTON_CSS).toMatch(/\.wrap\.movable:not\(\.compact\)\s+\.grip\s*\{/);
    expect(VIDEO_BUTTON_CSS).toMatch(/\.wrap\.movable:not\(\.compact\)\s+\.grip::before\s*\{/);
    expect(VIDEO_BUTTON_CSS).not.toMatch(/background-repeat:\s*space/);
    expect(VIDEO_BUTTON_CSS).toMatch(/\.wrap\.theme-light\.movable:not\(\.compact\)\s+\.grip:hover/);
  });
});

describe('general byte-range & cookie fixes', () => {
  it('strips bytestart/byteend/byterange params without touching signatures', () => {
    const sliced = 'https://scontent.cdninstagram.com/o1/v/t16/f2/m86/clip.mp4?_nc_cat=101&bytestart=0&byteend=65535&oh=abc&oe=def';
    expect(stripByteRangeParams(sliced)).toBe(
      'https://scontent.cdninstagram.com/o1/v/t16/f2/m86/clip.mp4?_nc_cat=101&oh=abc&oe=def',
    );
    expect(stripByteRangeParams('https://example.com/v.mp4?token=123')).toBe('https://example.com/v.mp4?token=123');
  });

  it('upgrades a sliced media item to its full URL and preserves cookies/headers', () => {
    const slicedUrl = 'https://cdn.example.com/video.mp4?bytestart=0&byteend=131071&sig=1';
    const fullUrl = 'https://cdn.example.com/video.mp4?sig=1';
    const base: MediaItem = {
      key: mediaKey(slicedUrl),
      url: slicedUrl,
      kind: 'video',
      streamKind: 'direct',
      name: 'video',
      size: 131072,
      ts: 1,
    };
    const next: MediaItem = {
      ...base,
      url: fullUrl,
      size: 2_000_000,
      sentCookie: 'sid=abc',
      headers: { Referer: 'https://example.com/' },
      ts: 2,
    };
    const res = addMedia([base], next);
    expect(res.changed).toBe(true);
    expect(res.list).toHaveLength(1);
    expect(res.list[0]).toMatchObject({
      url: fullUrl,
      size: 2_000_000,
      sentCookie: 'sid=abc',
      headers: { Referer: 'https://example.com/' },
    });
  });

  it('requires matching protocol for CHIPS partitioned cookies', () => {
    const cookies = [{ name: 'part', value: '1', partitionKey: { topLevelSite: 'https://example.com' } }];
    expect(filterPartitionedCookies(cookies, ['http://example.com/page'])).toEqual([]);
    expect(filterPartitionedCookies(cookies, ['https://sub.example.com/page'])).toHaveLength(1);
  });
});
