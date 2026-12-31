import { beforeEach, describe, expect, it, vi } from 'vitest';
import type { MediaItem } from '../src/shared/media';

const sent: Array<Record<string, unknown>> = [];
vi.mock('../src/background/native', () => ({ native: { request: async (m: Record<string, unknown>) => (sent.push(m), { ok: true }) } }));
vi.mock('../src/background/state', () => ({ getState: async () => ({ settings: { excludedSites: ['blocked.test'] } }) }));
vi.mock('../src/background/context', () => ({ cookieHeaderFor: async () => 'a=1', userAgent: () => 'UA' }));
const tabMedia: MediaItem[] = [];
vi.mock('../src/background/sniffer', () => ({ getTabMedia: async () => tabMedia }));
const PAGE = 'https://site.test/videos/7/';
const tab = { id: 1, url: PAGE, incognito: false };
vi.stubGlobal('chrome', { runtime: { getURL: () => 'chrome-extension://prism/' }, tabs: { query: async () => [tab] } });

/** What the site still sends, with its size; player addresses lead on to a signed link. */
const site: Record<string, { size: number; to?: string }> = {};
let html = '';
vi.stubGlobal('fetch', async (url: string) => {
  if (url === PAGE) return new Response(html, { headers: { 'content-type': 'text/html' } });
  const f = site[url];
  const r = f ? new Response('x', { status: 206, headers: { 'content-type': 'video/mp4', 'content-range': `bytes 0-0/${f.size}` } }) : new Response('no', { status: 403 });
  Object.defineProperty(r, 'url', { value: f?.to ?? url });
  return r;
});

const { pageFiles } = await import('../src/shared/page-files');
const { renewLinks } = await import('../src/background/renew');
const media = (url: string, size: number) => ({ key: url, url, kind: 'video', streamKind: 'direct', name: 'film.mp4', mime: 'video/mp4', size, ts: 1 }) as MediaItem;
const old = 'https://cdn.test/f?time=1';
const wanted = { id: 'd1', n: 4, pageUrl: PAGE, url: old, size: 8_000_000, quality: '1080p' };

describe('new links for downloads whose link expired', () => {
  beforeEach(() => {
    sent.length = tabMedia.length = 0;
    tab.incognito = false;
    html = '';
    for (const k of Object.keys(site)) delete site[k];
  });

  it('takes a link of the open page that still works', async () => {
    tabMedia.push(media(old, 8_000_000), media('https://cdn.test/f?time=2', 8_000_000), media('https://cdn.test/f?time=3', 8_000_000));
    site['https://cdn.test/f?time=2'] = { size: 8_000_000 };
    await renewLinks([wanted]);
    expect(sent).toEqual([{ type: 'newLink', downloadId: 'd1', n: 4, pageUrl: PAGE, url: 'https://cdn.test/f?time=2', cookies: 'a=1', userAgent: 'UA' }]);
  });

  it('reads the qualities the page lists for its player', async () => {
    html = `<script>var t1a2 = { video_url: 'https:\\/\\/site.test\\/get_file\\/7.mp4\\/', video_url_text: '480p',
      video_alt_url: 'https://site.test/get_file/7_720p.mp4/', video_alt_url_text: '720p',
      video_alt_url2: 'https://site.test/get_file/7_big.mp4/?br=1&amp;x=2', video_alt_url2_text: '1080p' };</script>`;
    site['https://site.test/get_file/7_720p.mp4/'] = { size: 900, to: 'https://cdn.test/small?time=5' };
    site['https://site.test/get_file/7_big.mp4/?br=1&x=2'] = { size: 8_000_000, to: 'https://cdn.test/f?time=5' };
    expect(pageFiles(html, PAGE).map((f) => f.quality)).toEqual(['480p', '720p', '1080p']);
    await renewLinks([wanted]);
    expect(sent[0]).toMatchObject({ n: 4, url: 'https://cdn.test/f?time=5' });
  });

  it('never passes on another file, a private tab, an excluded site or a local address', async () => {
    tab.incognito = true;
    tabMedia.push(media('https://cdn.test/f?time=2', 8_000_000));
    html = `<a href="https://cdn.test/other.mp4">1080p</a><a href="https://blocked.test/f.mp4">x</a><a href="https://192.168.1.1/f.mp4">y</a>`;
    site['https://cdn.test/f?time=2'] = site['https://blocked.test/f.mp4'] = site['https://192.168.1.1/f.mp4'] = { size: 8_000_000 };
    site['https://cdn.test/other.mp4'] = { size: 900 };
    await renewLinks([wanted, { ...wanted, id: 'd2', pageUrl: 'https://blocked.test/v/1' }, { ...wanted, id: 'd3', pageUrl: 'http://localhost/v' }]);
    expect(sent.map((m) => [m.downloadId, m.url, m.why])).toEqual([
      ['d1', undefined, 'no file of the same size'],
      ['d2', undefined, 'excluded site'],
      ['d3', undefined, 'not a public page'],
    ]);
  });
});
