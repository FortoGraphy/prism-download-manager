import { beforeEach, describe, expect, it, vi } from 'vitest';
import { savedByFirefox } from '../src/shared/rules';

// #371 / #393: in Firefox the extension learned of most downloads only once the browser was
// writing them, and cancelled them after the app's answer. A small file was finished by then and
// kept (two copies). Now the responses Firefox would save are held on their headers, like
// Chromium's onDeterminingFilename, and a finished browser copy of an accepted download is removed.

type Listener = (...args: never[]) => unknown;
const on: { headers?: Listener; created?: Listener; determining?: Listener } = {};
const downloads = {
  cancel: vi.fn(async (_id: number) => {}),
  erase: vi.fn(async (_q: unknown) => [] as number[]),
  removeFile: vi.fn(async (_id: number) => {}),
  search: vi.fn(async (_q: unknown) => [] as Array<{ state: string }>),
  onCreated: { addListener: (f: Listener) => void (on.created = f) },
  onDeterminingFilename: { addListener: (f: Listener) => void (on.determining = f) },
};
(globalThis as unknown as { browser: unknown }).browser = {
  runtime: { id: 'prism@prismdl.site', getManifest: () => ({ version: '0.0.0' }) },
  storage: { local: { get: async () => ({}), set: async () => {} }, onChanged: { addListener: () => {} } },
  cookies: { getAll: async () => [], getAllCookieStores: async () => [] },
  i18n: { getMessage: () => '', getUILanguage: () => 'en' },
  webRequest: { onHeadersReceived: { addListener: (f: Listener) => void (on.headers = f) } },
  downloads,
};

let reply: { accepted: boolean } = { accepted: true };
const request = vi.fn(async (_msg: Record<string, unknown>) => reply);
vi.mock('../src/background/native', () => ({ native: { request: (msg: Record<string, unknown>) => request(msg) } }));
vi.mock('../src/background/badge', () => ({ showUnreachable: () => {} }));
const current = vi.hoisted(() => ({ settings: {} as Record<string, unknown> }));
vi.mock('../src/background/state', () => ({ getState: async () => ({ settings: current.settings, paused: false, settingsSource: 'app' }) }));

const { DEFAULT_SETTINGS } = await import('../src/shared/settings');
const { bypass, initChromiumCapture, initFirefoxCapture } = await import('../src/background/capture');
initFirefoxCapture();
initChromiumCapture();

const response = (url: string, headers: Record<string, string>) => ({
  url,
  method: 'GET',
  statusCode: 200,
  type: 'main_frame',
  documentUrl: 'https://example.com/page',
  responseHeaders: Object.entries(headers).map(([name, value]) => ({ name, value })),
});
const headers = (d: ReturnType<typeof response>) => (on.headers as (d: unknown) => unknown)(d);
const created = (item: Record<string, unknown>) =>
  (on.created as (i: unknown) => void)({ id: 7, state: 'in_progress', totalBytes: 2048, incognito: false, mime: 'application/zip', referrer: 'https://example.com/page', ...item });
const settle = () => new Promise((r) => setTimeout(r, 0));

beforeEach(() => {
  current.settings = { ...DEFAULT_SETTINGS };
  reply = { accepted: true };
  request.mockClear();
  for (const f of [downloads.cancel, downloads.erase, downloads.removeFile, downloads.search]) f.mockClear();
  downloads.cancel.mockImplementation(async () => {});
  downloads.search.mockImplementation(async () => []);
});

describe('which responses Firefox saves', () => {
  it('counts attachments and types it has nothing to show with', () => {
    expect(savedByFirefox('attachment; filename="a.pdf"', 'application/pdf')).toBe(true);
    for (const type of ['application/zip', 'application/octet-stream', 'binary/octet-stream', 'application/x-iso9660-image', 'application/x-msdownload; charset=binary', 'APPLICATION/X-7Z-COMPRESSED']) {
      expect(savedByFirefox(undefined, type), type).toBe(true);
    }
  });
  it('leaves out what it shows in the tab or handles itself', () => {
    for (const type of ['text/html', 'text/plain', 'image/png', 'video/mp4', 'audio/mpeg', 'application/pdf', 'application/json', 'application/xhtml+xml', 'application/rss+xml', 'application/javascript', 'application/ogg', 'application/x-xpinstall', 'application/x-x509-ca-cert', 'application/unknown', '', undefined]) {
      expect(savedByFirefox(undefined, type), String(type)).toBe(false);
    }
    expect(savedByFirefox('inline', 'text/html')).toBe(false);
  });
});

describe('Firefox capture', () => {
  it('holds a zip sent without Content-Disposition until the app takes it, then cancels the request (#371)', async () => {
    const held = headers(response('https://cdn.example.com/small.zip', { 'Content-Type': 'application/zip', 'Content-Length': '2048' }));
    expect(held).toBeInstanceOf(Promise);
    expect(await held).toEqual({ cancel: true });
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'download', url: 'https://cdn.example.com/small.zip', mime: 'application/zip', fileSize: 2048, source: 'capture', holdToCapture: false });
    // No browser download was created, so nothing to cancel or delete.
    expect(downloads.cancel).not.toHaveBeenCalled();
  });

  it('holds an ISO the same way (#393)', async () => {
    const res = await headers(response('https://releases.example.org/os-26.04-desktop-amd64.iso', { 'Content-Type': 'application/x-iso9660-image' }));
    expect(res).toEqual({ cancel: true });
    expect(request.mock.calls[0]![0]).toMatchObject({ url: 'https://releases.example.org/os-26.04-desktop-amd64.iso', filename: 'os-26.04-desktop-amd64.iso' });
  });

  it('lets a declined response go on, and does not offer its download to the app again', async () => {
    reply = { accepted: false };
    const url = 'https://bot-check.example.com/file.zip';
    expect(await headers(response(url, { 'Content-Type': 'application/octet-stream' }))).toEqual({});
    created({ url, filename: 'C:\\Users\\me\\Downloads\\file.zip' });
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(downloads.cancel).not.toHaveBeenCalled();
  });

  it('treats a reply without an explicit accepted: true as declined and starts no watch', async () => {
    reply = {} as { accepted: boolean };
    const url = 'https://example.com/no-accepted.zip';
    expect(await headers(response(url, { 'Content-Type': 'application/zip' }))).toEqual({});
    await settle();
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(request.mock.calls[0]![0]).toMatchObject({ type: 'download' });
    expect(downloads.cancel).not.toHaveBeenCalled();
  });

  it('answers at once for what Firefox shows, without asking the app', () => {
    for (const type of ['text/html; charset=utf-8', 'video/mp4', 'application/pdf']) {
      expect(headers(response('https://example.com/x', { 'Content-Type': type }))).toEqual({});
    }
    expect(headers({ ...response('https://example.com/a.zip', { 'Content-Type': 'application/zip' }), method: 'POST' })).toEqual({});
    expect(request).not.toHaveBeenCalled();
  });

  it('removes the browser copy that finished before the app took it (#371)', async () => {
    downloads.cancel.mockImplementation(async () => {
      throw new Error('Download 7 is already complete');
    });
    downloads.search.mockImplementation(async () => [{ state: 'complete' }]);
    created({ url: 'https://example.com/movie.mkv', mime: 'video/x-matroska', filename: 'C:\\Users\\me\\Downloads\\movie.mkv' });
    await settle();
    await settle();
    // One download hand-off (the toast watcher's later `status` polls don't count).
    expect(request.mock.calls.filter(([m]) => (m as { type?: string }).type === 'download')).toHaveLength(1);
    expect(downloads.removeFile).toHaveBeenCalledWith(7);
    expect(downloads.erase).toHaveBeenCalledWith({ id: 7 });
  });

  it('cancels a download still running, and deletes nothing', async () => {
    created({ url: 'https://example.com/big.mkv', mime: 'video/x-matroska', filename: 'C:\\Users\\me\\Downloads\\big.mkv' });
    await settle();
    expect(downloads.cancel).toHaveBeenCalledWith(7);
    expect(downloads.removeFile).not.toHaveBeenCalled();
    expect(downloads.erase).toHaveBeenCalledWith({ id: 7 });
  });

  it('keeps the browser download when the app declines, and skips its own downloads', async () => {
    reply = { accepted: false };
    created({ url: 'https://example.com/clip.mkv', mime: 'video/x-matroska', filename: 'C:\\Users\\me\\Downloads\\clip.mkv' });
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
    expect(downloads.cancel).not.toHaveBeenCalled();
    created({ url: 'https://example.com/other.mkv', byExtensionId: 'prism@prismdl.site' });
    await settle();
    expect(request).toHaveBeenCalledTimes(1);
  });
});

describe('capture only with the key (#191)', () => {
  it('leaves downloads to the browser unless the key was held, and tells the app it decided so', async () => {
    current.settings = { ...DEFAULT_SETTINGS, holdToCapture: true, bypassKey: 'alt' };
    expect(await headers(response('https://example.com/no-key.zip', { 'Content-Type': 'application/zip' }))).toEqual({});
    expect(request).not.toHaveBeenCalled();
    bypass.record('https://example.com/with-key.zip');
    expect(await headers(response('https://example.com/with-key.zip', { 'Content-Type': 'application/zip' }))).toEqual({ cancel: true });
    expect(request.mock.calls[0]![0]).toMatchObject({ url: 'https://example.com/with-key.zip', holdToCapture: true });
  });
  it('stays off with no key to hold', async () => {
    current.settings = { ...DEFAULT_SETTINGS, holdToCapture: true, bypassKey: 'none' };
    expect(await headers(response('https://example.com/any.zip', { 'Content-Type': 'application/zip' }))).toEqual({ cancel: true });
    expect(request.mock.calls[0]![0]).toMatchObject({ holdToCapture: false });
  });
});

describe('Chromium capture (unchanged)', () => {
  const item = { id: 3, url: 'https://example.com/a.zip', finalUrl: 'https://example.com/a.zip', filename: 'a.zip', mime: 'application/zip', totalBytes: 10, fileSize: 0, incognito: false, referrer: '' };
  it('cancels before releasing the held download, deleting nothing', async () => {
    const suggest = vi.fn();
    expect((on.determining as (i: unknown, s: unknown) => unknown)(item, suggest)).toBe(true);
    await settle();
    await settle();
    expect(downloads.cancel).toHaveBeenCalledWith(3);
    expect(downloads.removeFile).not.toHaveBeenCalled();
    expect(suggest).toHaveBeenCalledTimes(1);
  });
  it('releases a declined download to the browser', async () => {
    reply = { accepted: false };
    const suggest = vi.fn();
    (on.determining as (i: unknown, s: unknown) => unknown)({ ...item, id: 4 }, suggest);
    await settle();
    await settle();
    expect(downloads.cancel).not.toHaveBeenCalled();
    expect(suggest).toHaveBeenCalledTimes(1);
  });
});
