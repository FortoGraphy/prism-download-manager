import { describe, expect, it } from 'vitest';
import { type MediaItem } from '../src/shared/media';
import { type PosterHint, matchPosters } from '../src/background/posters';

const item = (over: Partial<MediaItem> & { url: string }): MediaItem => ({
  key: over.key ?? over.url,
  kind: 'video',
  streamKind: 'direct',
  name: 'v.mp4',
  ts: 0,
  ...over,
});

const hint = (url: string, frameUrl?: string): PosterHint => ({ url, ts: 0, ...(frameUrl ? { frameUrl } : {}) });

describe('matchPosters', () => {
  const mp4 = item({ key: 'mp4', url: 'https://cdn.x.test/videos/post720/master-720.mp4' });
  const hls = item({ key: 'hls', url: 'https://cdn.x.test/videos/live/master.m3u8?token=9', kind: 'hls', streamKind: 'hls' });

  it('prefers a same-origin hint sharing the stream directory', () => {
    const hints = [hint('https://cdn.x.test/other/teaser.jpg'), hint('https://cdn.x.test/videos/post720/cover.jpg'), hint('https://page.x.test/thumb.jpg', 'https://page.x.test/watch')];
    expect(matchPosters(hints, [mp4])).toEqual({ mp4: 'https://cdn.x.test/videos/post720/cover.jpg' });
  });

  it('falls back to a hint declared by the same frame when origins differ', () => {
    const hints = [hint('https://imgproxy.social.test/pic1', 'https://social.test/watch'), hint('https://unrelated.test/x.png')];
    const embedded = item({ key: 'e', url: 'https://media.social.test/a/b/c.mp4', frameUrl: 'https://social.test/watch' });
    expect(matchPosters(hints, [embedded])).toEqual({ e: 'https://imgproxy.social.test/pic1' });
  });

  it('ignores cross-origin hints that share no frame', () => {
    const hints = [hint('https://tracker.test/beacon.png', 'https://adframes.test/embed'), hint('https://other-cdn.test/photo.jpg')];
    expect(matchPosters(hints, [mp4, hls])).toEqual({});
  });

  it('returns an empty map when nothing matches', () => {
    expect(matchPosters([], [mp4, hls])).toEqual({});
    expect(matchPosters([hint('https://nowhere.test/a.jpg')], [item({ key: 'aud', url: 'https://audio.test/song.mp3', kind: 'audio', streamKind: 'direct' })])).toEqual({});
  });

  it('keeps first-declared order among equal-quality candidates', () => {
    const hints = [hint('https://cdn.x.test/videos/live/first.jpg'), hint('https://cdn.x.test/videos/live/second.jpg'), hint('https://cdn.x.test/videos/live/third.jpg')];
    expect(matchPosters(hints, [hls])).toEqual({ hls: 'https://cdn.x.test/videos/live/first.jpg' });
  });
});
