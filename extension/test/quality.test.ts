import { expect, it } from 'vitest';
import type { VideoOption } from '../src/shared/messages';
import { normalizeQuality, preferredOption } from '../src/shared/quality';

const option = (label: string, group: VideoOption['group'] = 'video'): VideoOption => ({ id: label, label, group });
const pick = (options: VideoOption[], preferred: number) => preferredOption(options, preferred)?.id;

it('takes the preferred quality, else the next lower one, else the lowest', () => {
  const all = ['2160p60 · WEBM', '1080p · MP4', '720p · MP4', '360p · MP4'].map((l) => option(l));
  expect(pick(all, 1080)).toBe('1080p · MP4');
  expect(pick(all, 1440)).toBe('1080p · MP4');
  expect(pick(all.slice(0, 2), 720)).toBe('1080p · MP4');
  expect(pick(all, 0)).toBeUndefined();
});

it('never picks another stream of the tab, sound alone or an unnamed quality', () => {
  expect(pick([option('720p · MP4', 'stream'), option('720p · M4A', 'audio'), option('MP4 · 5 MB', 'element')], 720)).toBeUndefined();
});

it('ignores a stored value that is no quality', () => {
  expect([undefined, 'x', 999, '720'].map(normalizeQuality)).toEqual([0, 0, 0, 720]);
});
