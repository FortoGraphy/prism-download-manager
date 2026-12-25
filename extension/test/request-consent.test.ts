import { describe, expect, it } from 'vitest';
import { CAPTURE_COOKIES_KEY } from '../src/shared/settings';

type Request = { requestId: string; url: string; requestHeaders: { name: string; value: string }[] };
type Changes = Record<string, { newValue?: unknown }>;
let sent: (request: Request) => void;
let changed: (changes: Changes, area: string) => void;
let resolveInitial: (prefs: Record<string, unknown>) => void;
const initial = new Promise<Record<string, unknown>>((resolve) => { resolveInitial = resolve; });

(globalThis as unknown as { chrome: unknown }).chrome = {
  storage: {
    local: { get: () => initial },
    onChanged: { addListener: (listener: typeof changed) => { changed = listener; } },
  },
  webRequest: {
    onSendHeaders: { addListener: (listener: typeof sent) => { sent = listener; } },
    onCompleted: { addListener() {} },
    onErrorOccurred: { addListener() {} },
  },
};

const { initRequestTracking, requestById, requestByUrl } = await import('../src/background/requests');

describe('request cookie retention', () => {
  it('starts private, clears both indexes on revocation and ignores a stale initial read', async () => {
    initRequestTracking();
    const url = 'https://example.org/report';
    const send = (requestId: string) => sent({ requestId, url, requestHeaders: [{ name: 'Cookie', value: 'sample=1' }] });
    send('1');
    expect(requestById('1')?.cookie).toBeUndefined();
    changed({ [CAPTURE_COOKIES_KEY]: { newValue: true } }, 'local');
    send('2');
    send('3');
    expect(requestById('2')?.cookie).toBe('sample=1');
    expect(requestByUrl(url)?.cookie).toBe('sample=1');
    changed({ [CAPTURE_COOKIES_KEY]: {} }, 'local');
    expect(requestById('2')?.cookie).toBeUndefined();
    expect(requestByUrl(url)?.cookie).toBeUndefined();
    resolveInitial({ [CAPTURE_COOKIES_KEY]: true });
    await initial;
    send('4');
    expect(requestById('4')?.cookie).toBeUndefined();
  });
});
