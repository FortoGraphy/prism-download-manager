import { afterEach, expect, it, vi } from 'vitest';
import { assist, eligible } from '../src/background/assist';
import type { MediaItem } from '../src/shared/media';

const request = vi.hoisted(() => vi.fn());
vi.mock('../src/background/native', () => ({ native: { request } }));
const page = 'https://player.example/watch';
const item: MediaItem = { key: 'test', name: 'movie.mp4', kind: 'video', streamKind: 'direct', mime: 'video/mp4', url: 'https://media.example/movie.mp4', ts: Date.now() };
afterEach(() => { vi.unstubAllGlobals(); request.mockReset(); });

it('restricts browser assistance to direct media in ordinary tabs', () => {
  const tab = { id: 8, url: page, incognito: false } as chrome.tabs.Tab;
  expect(eligible(item, page, tab, [])).toBe(true);
  expect(eligible(item, page, { ...tab, incognito: true }, [])).toBe(false);
  expect(eligible(item, page, tab, ['media.example'])).toBe(false);
  expect(eligible({ ...item, streamKind: 'hls' }, page, tab, [])).toBe(false);
  expect(eligible({ ...item, mime: 'text/html' }, page, tab, [])).toBe(false);
});

it.each([403, 206, 200])('rejects challenges, partial files and HTML (%i)', async status => {
  vi.stubGlobal('fetch', vi.fn(async () => new Response('error', { status, headers: { 'Content-Type': status === 200 ? 'text/html' : 'video/mp4' } })));
  await expect(assist(item, 'movie', page)).rejects.toThrow();
  expect(request).not.toHaveBeenCalled();
});

it('streams binary blocks in order without passing browser credentials or the signed URL to Prism', async () => {
  const bytes = Uint8Array.from({ length: 510123 }, (_, i) => i % 251);
  vi.stubGlobal('fetch', vi.fn(async () => new Response(bytes, { headers: { 'Content-Type': 'video/mp4', 'Content-Length': String(bytes.length) } })));
  request.mockResolvedValue({ session: 'test', ready: true });
  await assist(item, 'movie', page);
  await vi.waitFor(() => expect(request.mock.calls.at(-1)?.[0].action).toBe('finish'));
  const calls = request.mock.calls.map(c => c[0]);
  expect(JSON.stringify(calls)).not.toContain(item.url);
  const blocks = calls.filter(c => c.action === 'data');
  expect(blocks.map(c => c.offset)).toEqual([0, 196608, 393216]);
  const result = blocks.map(c => atob(c.data)).join('');
  expect(result.length).toEqual(bytes.length);
  expect(bytes.every((v, i) => result.charCodeAt(i) === v)).toBe(true);
});
