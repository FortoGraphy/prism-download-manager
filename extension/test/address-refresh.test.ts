import { beforeAll, describe, expect, it, vi } from 'vitest';
import type { RequestInfo } from '../src/background/requests';

const { nativeRequest, state } = vi.hoisted(() => ({
  nativeRequest: vi.fn(),
  state: { captureEnabled: true },
}));
vi.mock('../src/background/native', () => ({ native: { request: nativeRequest } }));
vi.mock('../src/background/badge', () => ({ showUnreachable: vi.fn() }));
vi.mock('../src/background/state', async () => {
  const { DEFAULT_SETTINGS } = await import('../src/shared/settings');
  return { getState: async () => ({ settings: { ...DEFAULT_SETTINGS, ...state }, paused: false }) };
});
const token = 'a'.repeat(32);
const landing = `http://127.0.0.1:5001/v1/address-refresh#${token}`;
const page = 'https://example.test/source';
const candidate = { url: 'https://example.test/file.zip', filename: 'file.zip', method: 'GET', referrer: page, pageUrl: page };
let commit: (arg: { url: string; tabId: number; frameId: number }) => void;
let sent: (arg: Record<string, unknown>) => void;
let tabUrl = landing;
const update = vi.fn(async (_id: number, { url }: { url: string }) => { tabUrl = url; });
(globalThis as unknown as { chrome: unknown }).chrome = {
  runtime: { getManifest: () => ({ version: '0.0.0' }) },
  tabs: { get: async () => ({ url: tabUrl, incognito: false }), update, onRemoved: { addListener: vi.fn() } },
  webNavigation: { onCommitted: { addListener: (listener: typeof commit) => { commit = listener; } } },
  webRequest: {
    onSendHeaders: { addListener: (listener: typeof sent) => { sent = listener; } },
    onCompleted: { addListener: vi.fn() },
    onErrorOccurred: { addListener: vi.fn() },
  },
  cookies: { getAll: async () => [] },
};

const { initAddressRefresh, refreshToken } = await import('../src/background/address-refresh');
const { maybeHandOff } = await import('../src/background/capture');
const { initRequestTracking, requestForDownload } = await import('../src/background/requests');

function request(overrides: Partial<RequestInfo> = {}): RequestInfo {
  return { requestId: 'r', url: candidate.url, method: 'GET', frameId: 0, type: 'main_frame',
    referer: page, tabId: 8, ts: Date.now() + 1, ...overrides };
}

beforeAll(async () => {
  nativeRequest.mockResolvedValueOnce({ ok: true, pageUrl: page });
  initAddressRefresh();
  commit({ url: landing, tabId: 8, frameId: 0 });
  await vi.waitFor(() => expect(update).toHaveBeenCalledWith(8, { url: page }));
  expect(nativeRequest).toHaveBeenCalledWith(expect.objectContaining({ type: 'refreshOpen', token }), expect.anything());
});

describe('browser-assisted address refresh', () => {
  it('only claims an exact loopback landing URL', () => {
    expect(refreshToken(landing)).toBe(token);
    expect(refreshToken(landing.replace('127.0.0.1', 'localhost'))).toBeUndefined();
    expect(refreshToken(landing.replace('#', '?token='))).toBeUndefined();
  });

  it('keeps a declined or ambiguous candidate in the browser', async () => {
    nativeRequest.mockClear();
    nativeRequest.mockResolvedValueOnce({ ok: true, matched: true, accepted: false });
    await expect(maybeHandOff({ candidate, req: request(), incognito: false })).resolves.toBe(false);
    expect(nativeRequest.mock.calls.map(([message]) => message.type)).toEqual(['refreshDownload']);
    await expect(maybeHandOff({ candidate, req: request({ ambiguous: true }), incognito: false })).resolves.toBe(false);
    await expect(maybeHandOff({ candidate, incognito: false })).resolves.toBe(false);
    expect(nativeRequest).toHaveBeenCalledTimes(1);
  });

  it('preserves ordinary capture in other tabs and keeps unrelated files from the refresh tab in the browser', async () => {
    nativeRequest.mockClear();
    nativeRequest.mockResolvedValueOnce({ ok: true, accepted: true });
    await expect(maybeHandOff({ candidate, req: request({ tabId: 9 }), incognito: false })).resolves.toBe(true);
    expect(nativeRequest.mock.calls.map(([message]) => message.type)).toEqual(['download']);

    nativeRequest.mockClear();
    nativeRequest.mockResolvedValueOnce({ ok: true, matched: false });
    await expect(maybeHandOff({ candidate, req: request(), incognito: false })).resolves.toBe(false);
    expect(nativeRequest.mock.calls.map(([message]) => message.type)).toEqual(['refreshDownload']);
  });

  it('allows the browser to cancel only an accepted refresh', async () => {
    nativeRequest.mockClear();
    nativeRequest.mockResolvedValueOnce({ ok: true, matched: true, accepted: true });
    await expect(maybeHandOff({ candidate, req: request(), incognito: false })).resolves.toBe(true);
    expect(nativeRequest.mock.calls.map(([message]) => message.type)).toEqual(['refreshDownload']);
  });

  it('uses the new original request to disambiguate a reused redirect destination', () => {
    initRequestTracking();
    const first = 'https://example.test/link?epoch=old';
    const fresh = 'https://example.test/link?epoch=new';
    const send = (url: string, requestId: string, tabId: number) =>
      sent({ url, requestId, tabId, method: 'GET', frameId: 0, type: 'main_frame' });
    send(first, 'old', 9);
    send(candidate.url, 'old', 9);
    send(fresh, 'new', 8);
    send(candidate.url, 'new', 8);

    expect(requestForDownload(fresh, candidate.url)).toMatchObject({ requestId: 'new', tabId: 8, ambiguous: false });
    expect(requestForDownload(first, candidate.url)).toMatchObject({ ambiguous: true });
  });
});
