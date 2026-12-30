import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { MediaItem } from '../src/shared/media';
import type { VideoOption } from '../src/shared/messages';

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
vi.mock('../src/background/state', () => ({ getState: async () => ({ settings }) }));
vi.mock('../src/background/sniffer', () => ({ getTabMedia: async () => media, mediaSourcePage: () => undefined }));

const { videoOptions, sendVideo } = await import('../src/background/video');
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

  it('resolves an embedded player while retaining its publisher as the source webpage', async () => {
    const pageUrl = 'https://www.youtube.com/embed/video';
    const publisher = 'https://example.com/story/42';
    const result = await videoOptions({ pageUrl, title: 't' }, tab(publisher));
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'probeVideo', pageUrl });
    expect(result).toMatchObject({ pageUrl, tabUrl: publisher, options: [{ sourcePage: publisher }] });
  });

  it('sends nothing for a site on "Never capture on these sites"', async () => {
    media = [dash('https://cdn.bank.example/v.mpd', 'https://bank.example/v')];
    const res = await ask('https://bank.example/v');
    expect(res.options).toEqual([]);
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
  });

  it('checks exclusions again before handing off a selected video', async () => {
    const player = 'https://player.example/embed/42';
    const publisher = 'https://bank.example/story/42';
    for (const option of [
      { id: 'fmt:best', label: 'Best', group: 'video', formatId: 'best' },
      { id: 'stream', label: 'Video', group: 'stream', stream: { url: 'https://cdn.example/video.mp4', kind: 'direct' } },
    ] as const) {
      await expect(sendVideo(player, 'Video', option, tab(publisher), publisher)).rejects.toThrow();
    }
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
  });

  it('does not probe a stream from an excluded host embedded on another site', async () => {
    media = [dash('https://bank.example/private.mpd', 'https://publisher.example/story')];
    const result = await ask('https://publisher.example/story');
    expect(result.options).toEqual([]);
    expect(request).not.toHaveBeenCalled();
    expect(getAll).not.toHaveBeenCalled();
  });

  it('does not hand off a popup stream from an excluded player frame', async () => {
    const publisher = 'https://publisher.example/story';
    const option: VideoOption = {
      id: 'stream', label: 'Video', group: 'stream', frameUrl: 'https://bank.example/player',
      stream: { url: 'https://cdn.example/video.mp4', kind: 'direct' },
    };
    await expect(sendVideo(publisher, 'Video', option, tab(publisher), publisher)).rejects.toThrow();
    expect(getAll).not.toHaveBeenCalled();
    expect(request).not.toHaveBeenCalled();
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
