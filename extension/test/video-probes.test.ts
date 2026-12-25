import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { MediaItem } from '../src/shared/media';

// Instagram and JioHotstar locked accounts after the video button sent their session to yt-dlp
// on its own. No probe for an excluded or account-locking site may read the cookie store; an
// account-locking site's page still goes to yt-dlp, without cookies, as *Add URL* sends it.
const getAll = vi.fn(async () => [{ name: 'sessionid', value: 's1', path: '/' }]);
(globalThis as unknown as { chrome: unknown }).chrome = {
  runtime: { getManifest: () => ({ version: '0.0.0' }) },
  storage: { local: { get: async () => ({}), set: async () => {} }, onChanged: { addListener: () => {} } },
  cookies: { getAll, getAllCookieStores: async () => [] },
};

const request = vi.fn(async (_msg: { type: string; cookies?: string }) => ({ formats: [{ id: '720p', label: '720p', kind: 'video' }] }));
let media: MediaItem[] = [];
const settings = { videoSites: ['youtube.com', 'instagram.com', 'facebook.com'], excludedSites: ['bank.example'] };
vi.mock('../src/background/native', () => ({ native: { request: (msg: { type: string }) => request(msg) } }));
vi.mock('../src/background/state', () => ({ getConnection: () => ({ state: 'connected' }), getState: async () => ({ settings }) }));
vi.mock('../src/background/sniffer', () => ({ getTabMedia: async () => media }));

const { sendPlayingMedia, videoOptions } = await import('../src/background/video');
const { cookieHeaderFor } = await import('../src/background/context');

const dash = (url: string, pageUrl: string): MediaItem => ({ key: url, url, kind: 'dash', streamKind: 'dash', name: 'master.mpd', frameUrl: pageUrl, ts: 0 } as MediaItem);
const tab = (url: string) => ({ id: 1, url, incognito: false }) as chrome.tabs.Tab;
const ask = (url: string) => videoOptions({ pageUrl: url, title: 't' }, tab(url));

beforeEach(() => {
  getAll.mockClear();
  request.mockClear();
  media = [];
});

describe('video button probes', () => {
  it('reads a video site with its cookies (the mocks do see a probe)', async () => {
    await ask('https://www.youtube.com/watch?v=x');
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'probeVideo', cookies: 'sessionid=s1' });
  });

  it('sends nothing for a site on "Never capture on these sites"', async () => {
    media = [dash('https://cdn.bank.example/v.mpd', 'https://bank.example/v')];
    const res = await ask('https://bank.example/v');
    expect(res.options).toEqual([]);
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
  });

  it('reads Instagram and Facebook with yt-dlp, but without their session (#240)', async () => {
    const res = await ask('https://www.facebook.com/watch/?v=1');
    await ask('https://www.instagram.com/reel/abc/');
    expect(request.mock.calls.map((c) => c[0])).toMatchObject([
      { type: 'probeVideo', pageUrl: 'https://www.facebook.com/watch/?v=1', cookies: '' },
      { type: 'probeVideo', pageUrl: 'https://www.instagram.com/reel/abc/', cookies: '' },
    ]);
    expect(res.source).toBe('probe');
    expect(getAll).not.toHaveBeenCalled();
  });

  it('reads no Hotstar manifest, but still lists the stream', async () => {
    media = [dash('https://hses9.hotstar.com/videos/hotstarint/master.mpd', 'https://www.hotstar.com/in/shows/x')];
    const res = await ask('https://www.hotstar.com/in/shows/x');
    expect(res.options).toHaveLength(1);
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
  });

  it('gives an account-locking site no cookies, not even the browser-sent ones', async () => {
    expect(await cookieHeaderFor('https://i.instagram.com/api/v1/x', false, 'sessionid=s1')).toBe('');
    expect(await cookieHeaderFor('https://www.example.com/a.mp4', false)).toBe('sessionid=s1');
  });
});

describe('players whose address redirects to a signed file', () => {
  const page = 'https://player.example/watch';
  const src = 'https://player.example/get_video/42/';
  const file = { key: 'https://cdn.example/r.php?sig=1', url: 'https://cdn.example/r.php?sig=1', originalUrl: src, kind: 'video', streamKind: 'direct', mime: 'video/mp4', size: 5000000, name: 'r.php', ts: 1 } as MediaItem;

  it('sends the file the browser received, not the address that redirects', async () => {
    media = [file];
    const menu = await videoOptions({ pageUrl: page, title: 't', sources: [{ url: src }] }, tab(page));
    expect(menu.options.map((o) => [o.group, o.stream?.url])).toEqual([['element', file.url]]);
    expect(await sendPlayingMedia(src, page, tab(page))).toBe(true);
    expect(request).toHaveBeenCalledWith(expect.objectContaining({ type: 'video', streams: [expect.objectContaining({ url: file.url })] }));
  });
  it('sends nothing before the video was played, and leaves ordinary addresses to the caller', async () => {
    media = [];
    expect((await videoOptions({ pageUrl: page, title: 't', sources: [{ url: src }] }, tab(page))).options).toEqual([]);
    await expect(sendPlayingMedia(src, page, tab(page))).rejects.toThrow();
    expect(await sendPlayingMedia('https://cdn.example/movie.mp4', page, tab(page))).toBe(false);
    expect(request).not.toHaveBeenCalled();
  });
});
