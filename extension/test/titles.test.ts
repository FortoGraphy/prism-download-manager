import { describe, expect, it } from 'vitest';
import { bestTitle, cleanTitle, isPlaceholderTitle } from '../src/shared/titles';

// #321: Facebook and Douyin videos were named after their IDs.
describe('video titles', () => {
  it("knows yt-dlp's names for a video it found no title for", () => {
    for (const t of ['Facebook video #1234567890123456', 'douyin video #7301234567890123456', 'TikTok video #7301234567890123456', 'Video #12345']) {
      expect(isPlaceholderTitle(t), t).toBe(true);
    }
  });

  it('knows a bare ID and a tab named after the site', () => {
    for (const t of ['1234567890123456', '7301234567890123456_n.mp4', '456789123_1234567890_n', 'Facebook', 'facebook', 'Watch', 'Reels', '抖音', '抖音-记录美好生活', '', '  ', undefined]) {
      expect(isPlaceholderTitle(t), String(t)).toBe(true);
    }
  });

  it('leaves real titles alone, digits and all', () => {
    for (const t of ['Sunset over Prague', 'iPhone15 review', 'Top 10 goals of 2024', '2024', 'Ep. 12345678 of a long series', 'Video of the day', '日落 #旅行']) {
      expect(isPlaceholderTitle(t), t).toBe(false);
    }
  });

  it('drops notification counters and the site name from tab titles', () => {
    expect(cleanTitle('(3) Sunset over Prague - YouTube')).toBe('Sunset over Prague');
    expect(cleanTitle('(12+) Sunset over Prague | Facebook')).toBe('Sunset over Prague');
    expect(cleanTitle('日落时分的布拉格 - 抖音')).toBe('日落时分的布拉格');
    expect(cleanTitle('My clip - TikTok')).toBe('My clip');
    expect(cleanTitle('Line one\n\n  line two ')).toBe('Line one line two');
    // Only a site's name, and only after a spaced separator.
    expect(cleanTitle('Foo - Bar')).toBe('Foo - Bar');
    expect(cleanTitle('my-youtube')).toBe('my-youtube');
  });

  it('keeps a long post text to a file-name length, at a word', () => {
    const long = `${'word '.repeat(60)}end`;
    const s = cleanTitle(long);
    expect(s.length).toBeLessThanOrEqual(151);
    expect(s.endsWith('word…')).toBe(true);
  });

  it("picks the first that names the video: yt-dlp's, the post's text, the tab's", () => {
    expect(bestTitle('Facebook video #1234567890123456', 'Our trip to the mountains 🏔️', '(2) Facebook')).toBe('Our trip to the mountains 🏔️');
    expect(bestTitle(undefined, '日落时分的布拉格 - 抖音')).toBe('日落时分的布拉格');
    expect(bestTitle('A real yt-dlp title', 'post text')).toBe('A real yt-dlp title');
    expect(bestTitle('Facebook video #1234567890123456', '(2) Facebook')).toBe('');
    expect(bestTitle()).toBe('');
  });
});
