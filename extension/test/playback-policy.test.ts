import { describe, expect, it } from 'vitest';
import { type MediaItem } from '../src/shared/media';
import { applyPlayback, canSeek, hoverPlayable, seekAttrs } from '../src/popup/playback-policy';

const item = (over: Partial<MediaItem> & { url: string }): MediaItem => ({
  key: over.key ?? over.url,
  kind: 'video',
  streamKind: 'direct',
  name: 'v.mp4',
  ts: 0,
  ...over,
});

describe('applyPlayback (one preview at a time)', () => {
  it('idle → play(k) activates k with no stops', () => {
    expect(applyPlayback({ active: null }, { type: 'play', key: 'a' })).toEqual({ state: { active: 'a' }, effects: [] });
  });

  it('playing A then play B stops A and activates B, in order', () => {
    expect(applyPlayback({ active: 'A' }, { type: 'play', key: 'B' })).toEqual({
      state: { active: 'B' },
      effects: [{ type: 'stop', key: 'A' }],
    });
  });

  it('replaying the same key keeps it active with no stops', () => {
    expect(applyPlayback({ active: 'A' }, { type: 'play', key: 'A' })).toEqual({ state: { active: 'A' }, effects: [] });
  });

  it('pause of the active key clears it; pause of another changes nothing', () => {
    expect(applyPlayback({ active: 'A' }, { type: 'pause', key: 'A' })).toEqual({ state: { active: null }, effects: [] });
    expect(applyPlayback({ active: 'A' }, { type: 'pause', key: 'B' })).toEqual({ state: { active: 'A' }, effects: [] });
  });

  it('stop is a no-op when nothing plays, and stops only the matching live row', () => {
    expect(applyPlayback({ active: null }, { type: 'stop', key: 'x' })).toEqual({ state: { active: null }, effects: [] });
    expect(applyPlayback({ active: 'A' }, { type: 'stop', key: 'B' })).toEqual({ state: { active: 'A' }, effects: [] });
    expect(applyPlayback({ active: 'A' }, { type: 'stop', key: 'A' })).toEqual({ state: { active: null }, effects: [{ type: 'stop', key: 'A' }] });
  });

  it('swap behaves like play for the incoming key', () => {
    expect(applyPlayback({ active: 'A' }, { type: 'swap', key: 'C' })).toEqual({
      state: { active: 'C' },
      effects: [{ type: 'stop', key: 'A' }],
    });
  });
});

describe('seek gating', () => {
  it('seeking requires observed Range support', () => {
    expect(canSeek(false)).toBe(false);
    expect(canSeek(true)).toBe(true);
  });

  it('disabled seek carries both accessibility attributes until Range is proven', () => {
    expect(seekAttrs(false)).toContain('disabled');
    expect(seekAttrs(false)).toContain('aria-disabled="true"');
    expect(seekAttrs(true)).toBe('');
  });
});

describe('hoverPlayable (progressive video only)', () => {
  const table = [
    ['video direct', item({ url: 'https://cdn.test/a.mp4', kind: 'video', streamKind: 'direct' }), true],
    ['hls manifest', item({ url: 'https://cdn.test/a.m3u8', kind: 'hls', streamKind: 'hls' }), false],
    ['dash manifest', item({ url: 'https://cdn.test/a.mpd', kind: 'dash', streamKind: 'dash' }), false],
    ['audio direct', item({ url: 'https://cdn.test/a.mp3', kind: 'audio', streamKind: 'direct' }), false],
    ['segment', item({ url: 'https://cdn.test/a.ts', kind: 'segment', streamKind: 'direct' }), false],
  ] as const;

  it.each(table)('%s → hover preview %s', (_label, m, expected) => {
    expect(hoverPlayable(m)).toBe(expected);
  });
});
