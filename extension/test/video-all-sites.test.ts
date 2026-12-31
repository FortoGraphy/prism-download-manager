import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { MediaItem } from '../src/shared/media';

const getAll = vi.fn(async () => [{ name: 'sid', value: 'abc', path: '/' }]);
(globalThis as unknown as { chrome: unknown }).chrome = {
  runtime: { getManifest: () => ({ version: '0.0.0' }) },
  storage: { local: { get: async () => ({}), set: async () => {} }, onChanged: { addListener: () => {} } },
  cookies: { getAll, getAllCookieStores: async () => [] },
};

const request = vi.fn();
let media: MediaItem[] = [];
let state: {
  settings: { videoSites: string[]; excludedSites: string[] };
  pausedSites: string[];
  probeAllSites: boolean;
} = {
  settings: { videoSites: ['youtube.com'], excludedSites: ['blocked.example'] },
  pausedSites: [],
  probeAllSites: true,
};

vi.mock('../src/background/native', () => ({ native: { request: (msg: unknown, opts?: unknown) => request(msg, opts) } }));
vi.mock('../src/background/state', () => ({ getState: async () => state, getConnection: () => ({ state: 'connected' }) }));
vi.mock('../src/background/sniffer', () => ({
  getTabMedia: async () => media,
  getTabSubtitles: () => [],
  matchRangedForPlayer: async () => undefined,
}));

const { downloadSubtitle, videoOptions } = await import('../src/background/video');
const tab = (url: string) => ({ id: 7, url, incognito: false }) as chrome.tabs.Tab;

beforeEach(() => {
  request.mockReset();
  getAll.mockClear();
  media = [];
  state = {
    settings: { videoSites: ['youtube.com'], excludedSites: ['blocked.example'] },
    pausedSites: [],
    probeAllSites: true,
  };
});

describe('all-sites yt-dlp probing and declared fallback', () => {
  it('probes non-listed sites with yt-dlp when probeAllSites is enabled', async () => {
    request.mockResolvedValueOnce({ title: 'Course Lesson', formats: [{ id: '1080', label: '1080p', kind: 'video' }] });
    const res = await videoOptions({ pageUrl: 'https://course.example/lesson/1', title: 'Lesson' }, tab('https://course.example/lesson/1'));
    expect(request).toHaveBeenCalledTimes(1);
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'probeVideo', pageUrl: 'https://course.example/lesson/1' });
    expect(res.source).toBe('probe');
    expect(res.options[0]?.formatId).toBe('1080');
  });

  it('falls back to declared VideoObject embed probe when the page itself returns no formats', async () => {
    request
      .mockResolvedValueOnce({ formats: [] })
      .mockResolvedValueOnce({ title: 'Declared Video', formats: [{ id: '720', label: '720p', kind: 'video' }] });
    const res = await videoOptions(
      {
        pageUrl: 'https://blog.example/post',
        title: 'Blog',
        declared: [{ url: 'https://player.example/embed/42', source: 'jsonld', isDirect: false }],
      },
      tab('https://blog.example/post'),
    );
    expect(request).toHaveBeenCalledTimes(2);
    expect(request.mock.calls[1]![0]).toMatchObject({ type: 'probeVideo', pageUrl: 'https://player.example/embed/42' });
    expect(res.source).toBe('probe');
    expect(res.title).toBe('Declared Video');
  });

  it('falls back to sniffed streams and skips probing when probeAllSites is disabled', async () => {
    state.probeAllSites = false;
    media = [{ key: 'k1', url: 'https://cdn.example/video.mp4', kind: 'video', streamKind: 'direct', name: 'video.mp4', ts: 1 }];
    const res = await videoOptions({ pageUrl: 'https://other.example/watch', title: 'Other' }, tab('https://other.example/watch'));
    expect(request).not.toHaveBeenCalled();
    expect(res.source).toBe('sniffed');
    expect(res.options).toHaveLength(1);
  });

  it('respects per-site pause without probing or reading cookies', async () => {
    state.pausedSites = ['paused.example'];
    const res = await videoOptions({ pageUrl: 'https://paused.example/v', title: 'Paused' }, tab('https://paused.example/v'));
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
    expect(res.options).toEqual([]);
  });

  it('merges DOM subtitles into the video options result', async () => {
    request.mockResolvedValueOnce({ formats: [{ id: 'best', label: 'Best', kind: 'video' }] });
    const res = await videoOptions(
      {
        pageUrl: 'https://video.example/1',
        title: 'V',
        subs: [{ url: 'https://cdn.example/sub.en.vtt', ext: 'vtt', label: 'English' }],
      },
      tab('https://video.example/1'),
    );
    expect(res.subtitles).toHaveLength(1);
    expect(res.subtitles?.[0]).toMatchObject({ lang: 'en', label: 'English' });
  });

  it('probes postUrl instead of feed pageUrl on non-listed sites', async () => {
    request.mockResolvedValueOnce({ title: 'Fediverse Clip', formats: [{ id: '720', label: '720p', kind: 'video' }] });
    const res = await videoOptions(
      { pageUrl: 'https://video.example/feed', postUrl: 'https://video.example/@alice/clip/99', title: 'Feed' },
      tab('https://video.example/feed'),
    );
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'probeVideo', pageUrl: 'https://video.example/@alice/clip/99' });
    expect(res.source).toBe('probe');
  });

  it('sends detected subtitles via standard download request with referer and cookies', async () => {
    request.mockResolvedValueOnce({ accepted: true });
    await downloadSubtitle(
      'https://video.example/watch/1',
      'My Lesson: Part 1',
      { url: 'https://cdn.example/subs/en.vtt', ext: 'vtt', lang: 'en', referer: 'https://video.example/', origin: 'https://video.example' },
      tab('https://video.example/watch/1'),
    );
    expect(request).toHaveBeenCalledTimes(1);
    expect(request.mock.calls[0]![0]).toMatchObject({
      type: 'download',
      url: 'https://cdn.example/subs/en.vtt',
      filename: 'My Lesson Part 1.en.vtt',
      referrer: 'https://video.example/',
      headers: { Origin: 'https://video.example' },
      cookies: 'sid=abc',
    });
  });
});
