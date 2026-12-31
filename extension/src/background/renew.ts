/**
 * New links for downloads whose link expired (#324). Sites sign their links for an hour or so,
 * which a big video outlasts. The video's page has a new one: its open tab may have received it
 * already, else the page is read again, without opening it. Only a file of the same size counts.
 */
import { api } from '../shared/api';
import { totalSize, visibleMedia } from '../shared/media';
import { likelyFirst, pageFiles } from '../shared/page-files';
import type { LinkWanted } from '../shared/protocol';
import { isExcluded, locksAccount } from '../shared/rules';
import { cookieHeaderFor, userAgent } from './context';
import { native } from './native';
import { getTabMedia } from './sniffer';
import { getState } from './state';

const POLL_MS = 10_000;
const LIMIT_MS = 60_000;
const MAX_PAGE = 8_000_000;
const MAX_LOOKS = 8;
const RULE = 324;

/** The page picks these addresses: nothing on this computer or its network. */
function isPublicHttps(url: string): boolean {
  if (!URL.canParse(url)) return false;
  const u = new URL(url);
  return u.protocol === 'https:' && !u.username && !u.password && u.hostname.includes('.') && !/^[\d.]+$|^\[|\.(?:local|localhost|internal|lan|home|arpa)\.?$/i.test(u.hostname);
}

/** Where the site leads to for one of its addresses, when that is a video of this size. */
async function look(url: string, size: number, signal: AbortSignal): Promise<string | undefined> {
  try {
    const r = await fetch(url, { credentials: 'include', cache: 'no-store', headers: { Range: 'bytes=0-0' }, signal: AbortSignal.any([signal, AbortSignal.timeout(10_000)]) });
    void r.body?.cancel().catch(() => {});
    const has = totalSize(r.status, r.headers.get('content-length') ?? undefined, r.headers.get('content-range') ?? undefined);
    return r.ok && isPublicHttps(r.url) && /^video\//i.test(r.headers.get('content-type') ?? '') && has === size ? r.url : undefined;
  } catch {
    signal.throwIfAborted();
    return undefined;
  }
}

/** Sites check which page asks for a file; from here the browser would name none. */
async function askingAs<T>(page: string, run: () => Promise<T>): Promise<T> {
  const rules = api.declarativeNetRequest;
  const rule = {
    id: RULE,
    action: { type: 'modifyHeaders', requestHeaders: [{ header: 'referer', operation: 'set', value: page }] },
    condition: {
      initiatorDomains: [new URL(api.runtime.getURL('')).hostname],
      requestDomains: [new URL(page).hostname.replace(/^www\./, '')],
      tabIds: [-1],
      resourceTypes: ['xmlhttprequest'],
    },
  } as unknown as chrome.declarativeNetRequest.Rule;
  await rules?.updateSessionRules({ removeRuleIds: [RULE], addRules: [rule] }).catch(() => {});
  try {
    return await run();
  } finally {
    await rules?.updateSessionRules({ removeRuleIds: [RULE] }).catch(() => {});
  }
}

async function readPage(page: string, signal: AbortSignal): Promise<string> {
  const r = await fetch(page, { credentials: 'include', cache: 'no-store', signal: AbortSignal.any([signal, AbortSignal.timeout(20_000)]) });
  if (!r.ok) throw new Error(`the page answered ${r.status}`);
  if (!/html/i.test(r.headers.get('content-type') ?? '') || Number(r.headers.get('content-length')) > MAX_PAGE) throw new Error('not a web page');
  return r.text();
}

export async function newLink(w: LinkWanted, signal: AbortSignal): Promise<string> {
  if (!isPublicHttps(w.pageUrl)) throw new Error('not a public page');
  const { excludedSites } = (await getState()).settings;
  if (isExcluded([w.pageUrl, w.url], excludedSites) || locksAccount(w.pageUrl, w.url)) throw new Error('excluded site');
  const allowed = (url: string) => url !== w.url && isPublicHttps(url) && !isExcluded([url], excludedSites) && !locksAccount(url);
  return askingAs(w.pageUrl, async () => {
    // The tab may be as old as the link was: only a link that still works will do.
    for (const tab of await api.tabs.query({}).catch(() => [])) {
      if (tab.id === undefined || tab.incognito || tab.url !== w.pageUrl) continue;
      const same = visibleMedia(await getTabMedia(tab.id)).filter((m) => m.streamKind === 'direct' && m.size === w.size && allowed(m.url));
      for (const m of same.reverse().slice(0, MAX_LOOKS)) if (await look(m.url, w.size, signal)) return m.url;
    }
    const files = pageFiles(await readPage(w.pageUrl, signal), w.pageUrl).filter((f) => allowed(f.url));
    for (const f of likelyFirst(files, w.quality).slice(0, MAX_LOOKS)) {
      const url = await look(f.url, w.size, signal);
      if (url && allowed(url)) return url;
    }
    throw new Error('no file of the same size');
  });
}

/** One page after another. */
export async function renewLinks(list: LinkWanted[]): Promise<void> {
  for (const w of list) {
    const found = await newLink(w, AbortSignal.timeout(LIMIT_MS)).then(
      async (url) => ({ url, cookies: await cookieHeaderFor(url, false), userAgent: userAgent() }),
      (e: Error) => ({ why: e.message }),
    );
    // Paused or deleted meanwhile: Prism doesn't want it any more.
    await native
      .request({ type: 'newLink', downloadId: w.id, n: w.n, pageUrl: w.pageUrl, ...found }, { timeoutMs: 15_000, noLaunch: true })
      .catch((e: Error) => console.debug('[prism] new link not taken:', e.message));
  }
}

let known = false;
let busy = false;

/** From the `hello` reply: an older app doesn't know the question. */
export function appRenewsLinks(yes: boolean): void {
  known = yes;
}

async function poll(): Promise<void> {
  if (!known || busy || !native.connected) return;
  busy = true;
  try {
    const { wanted } = await native.request({ type: 'linksWanted' }, { timeoutMs: 4000, noLaunch: true });
    // Asks on while it works: Prism takes silence for a closed browser.
    if (wanted?.length) line = line.then(() => renewLinks(wanted));
  } catch {
    known = false; // Until the next hello.
  } finally {
    busy = false;
  }
}

let line: Promise<void> = Promise.resolve();

export function initRenewing(): void {
  setInterval(() => void poll(), POLL_MS);
}
