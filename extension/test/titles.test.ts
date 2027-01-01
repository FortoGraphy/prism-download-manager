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

  it('extracts the real filename when a direct media tab uses its URL as the title', () => {
    const longToken = 'a'.repeat(130);
    expect(cleanTitle(`psv4.vkuserphoto.ru/s/v1/d2/${longToken}/My_Movie_2026_HD-480p.mp4`)).toBe('My_Movie_2026_HD-480p');
    expect(bestTitle(undefined, `psv4.vkuserphoto.ru/s/v1/d2/${longToken}/My_Movie_2026_HD-1080p.mp4`)).toBe('My_Movie_2026_HD-1080p');
    expect(cleanTitle('https://cdn.example.com:8443/videos/My%20Clip%20(2026).mkv?token=xyz#t=10')).toBe('My Clip (2026)');
    expect(bestTitle('https://cdn.example.com/v/1234567890123456.mp4', 'Real Title')).toBe('Real Title');
    expect(cleanTitle('https://example.com/?x=1')).toBe('');
    // Real titles containing slashes or hostnames with surrounding words stay intact.
    expect(cleanTitle('Part 1 / Intro')).toBe('Part 1 / Intro');
    expect(cleanTitle('2026/01/02 recap')).toBe('2026/01/02 recap');
    expect(cleanTitle('Watch on example.com/live today')).toBe('Watch on example.com/live today');
  });
});
