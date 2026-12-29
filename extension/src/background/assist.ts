import { native } from './native';
import type { MediaItem } from '../shared/media';
import { isExcluded, locksAccount } from '../shared/rules';

const allowed = new Set(['video/mp4', 'video/webm', 'video/quicktime', 'audio/mp4', 'audio/mpeg', 'audio/ogg', 'audio/webm', 'audio/flac', 'audio/wav']);

export function eligible(m: MediaItem, page: string, tab: chrome.tabs.Tab | undefined, exclusions: string[]): boolean {
  if (tab?.id === undefined || tab.incognito || m.streamKind !== 'direct' || !allowed.has(m.mime?.toLowerCase() ?? '')) return false;
  const sites = [page, tab.url, m.frameUrl, m.url];
  if (isExcluded(sites, exclusions) || locksAccount(...sites)) return false;
  const u = new URL(m.url);
  return u.protocol === 'https:' && !u.username && !u.password;
}

function encode(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 8192) binary += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(binary);
}

// One acknowledged block at a time bounds memory even when the disk is slow.
async function transfer(reader: ReadableStreamDefaultReader<Uint8Array>, session: string, size?: number): Promise<void> {
  const request = (action: 'ready' | 'finish' | 'data' | 'abort', offset?: number, data?: string) =>
    native.request({ type: 'browserMedia', action, session, offset, data }, { timeoutMs: 18000, noLaunch: true });
  try {
    const deadline = Date.now() + 150000;
    while (!(await request('ready')).ready) {
      if (Date.now() > deadline) throw new Error('Prism did not start in time');
      await new Promise(resolve => setTimeout(resolve, 500));
    }
    let offset = 0;
    for (;;) {
      let timedOut = false;
      const timer = setTimeout(() => {
        timedOut = true;
        void reader.cancel().catch(() => {});
      }, 60000);
      let result;
      try { result = await reader.read(); } finally { clearTimeout(timer); }
      if (timedOut) throw new Error('Browser read timed out');
      if (result.done) break;
      const bytes = result.value;
      for (let i = 0; i < bytes.length; i += 196608) {
        const part = bytes.subarray(i, i + 196608);
        await request('data', offset, encode(part));
        offset += part.length;
      }
    }
    if (!offset || (size !== undefined && offset !== size)) throw new Error('Incomplete file');
    await request('finish', offset);
  } catch {
    await request('abort').catch(() => {});
  } finally {
    await reader.cancel().catch(() => {});
  }
}

// Only called for an explicit menu choice matching a recent media response in this tab.
// Browser credentials stay inside the browser. Do not follow redirects or accept HTML.
export async function assist(m: MediaItem, title: string, pageUrl: string): Promise<void> {
  const abort = new AbortController();
  const timer = setTimeout(() => abort.abort(), 20000);
  try {
    const response = await fetch(m.url, { credentials: 'include', redirect: 'error', signal: abort.signal });
    clearTimeout(timer);
    const mime = response.headers.get('content-type')?.split(';')[0]?.trim().toLowerCase();
    if (response.status !== 200 || !response.body || !mime || !allowed.has(mime) || mime !== m.mime?.toLowerCase() ||
      response.headers.has('content-range') || response.headers.has('cdn-challenge') || response.headers.has('cf-mitigated')) {
      throw new Error('Browser did not receive a complete media response (HTTP ' + response.status + ')');
    }
    const length = Number(response.headers.get('content-length'));
    const size = !response.headers.has('content-encoding') && Number.isSafeInteger(length) && length > 0 ? length : undefined;
    if (size && m.size && size !== m.size) throw new Error('Media changed. Reload the player.');
    const reply = await native.request({ type: 'browserMedia', action: 'begin', title, pageUrl: new URL(pageUrl).origin, mime, size }, { timeoutMs: 15000 });
    if (!reply.session) throw new Error('Install Prism with Browser assist');
    void transfer(response.body.getReader(), reply.session, size);
  } catch (e) {
    abort.abort();
    throw e;
  } finally { clearTimeout(timer); }
}
