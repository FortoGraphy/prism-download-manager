import { t } from '../shared/i18n';
/**
 * Download capture.
 *
 * Chromium: `downloads.onDeterminingFilename` fires after the response headers
 * and before the Save-As dialog; we hold the download (return true), ask the
 * app, and on acceptance cancel + erase it. If the app is unreachable or
 * declines we call `suggest()` and the browser downloads normally (fail open).
 *
 * Firefox (no onDeterminingFilename): a download that exists is already being
 * written, and one the browser started can't be held or resumed
 * (`downloads.pause` drops what it had). So the responses Firefox is about to
 * save (an attachment, or a type it can't show: `savedByFirefox`) are decided
 * on their headers, the request held by a blocking `webRequest.onHeadersReceived`
 * as Chromium holds a download: accepted → the request is cancelled before any
 * file is written; declined or unreachable → the response goes on and Firefox
 * saves it. `downloads.onCreated` is the backstop for the rest (a type Firefox
 * may show but saved anyway): there the app is asked while the browser
 * downloads, so a small file can be finished by the time the app takes it.
 * That copy is removed then, so only Prism's is left (#371).
 */
import { BypassTracker } from '../shared/bypass';
import { api } from '../shared/api';
import type { NativeError } from '../shared/correlator';
import type { DownloadRequest } from '../shared/protocol';
import { type CaptureCandidate, decideCapture, filenameFromContentDisposition, filenameFromUrl, holdsToCapture, savedByFirefox } from '../shared/rules';
import { showUnreachable } from './badge';
import { CAPTURE_DEADLINE_MARGIN_MS, CAPTURE_TIMEOUT_MS, cookieHeaderFor, tabInfo, userAgent } from './context';
import { native } from './native';
import { refreshContext } from './address-refresh';
import { type RequestInfo, requestById, requestByUrl, requestForDownload } from './requests';
import { getState } from './state';

export const bypass = new BypassTracker();

/** Timing of the last hand-off (exposed for diagnostics / e2e). */
export const lastCapture: { url?: string; decidedMs?: number; deliveredMs?: number; result?: string } = {};

function basename(p: string | undefined): string | undefined {
  if (!p) return undefined;
  const b = p.split(/[\\/]/).pop();
  return b || undefined;
}

function sameOrigin(a: string, b: string): boolean {
  try {
    return new URL(a).origin === new URL(b).origin;
  } catch {
    return false;
  }
}

interface HandOffInput {
  candidate: CaptureCandidate;
  req?: RequestInfo;
  incognito: boolean;
  exactRequest?: boolean;
  /** Called once the rules say "capture", right before the app is asked. */
  onAsk?: () => void;
}

/**
 * Decides and, if captured, hands the download to the app.
 * Resolves `true` only when the app accepted it (the caller then cancels the browser download).
 */
export async function maybeHandOff({ candidate, req, incognito, exactRequest = false, onAsk }: HandOffInput): Promise<boolean> {
  const t0 = performance.now();
  const refresh = incognito ? undefined : await refreshContext(req, candidate.referrer, exactRequest);
  if (refresh?.uncertain) return false;
  const st = await getState();
  const isBypass = bypass.isActive([candidate.url, candidate.finalUrl, req?.originalUrl]);
  const decision = decideCapture(candidate, st.settings, { paused: st.paused, bypass: isBypass });
  if (!refresh?.session) lastCapture.url = candidate.url;
  else delete lastCapture.url;
  lastCapture.decidedMs = performance.now() - t0;
  delete lastCapture.deliveredMs;
  lastCapture.result = decision.capture ? 'pending' : undefined;
  if (!decision.capture) {
    lastCapture.result = `skipped: ${decision.reason}`;
    if (!refresh?.session) console.debug('[prism] not captured:', decision.reason, candidate.url);
    return false;
  }
  onAsk?.();
  const url = candidate.url;
  const finalUrl = candidate.finalUrl && candidate.finalUrl !== url ? candidate.finalUrl : undefined;
  // The page that started the download, as the browser's Referer names it: a download another site
  // started must not gain the SameSite=Strict cookies the browser withheld from it.
  const capture = { initiator: req?.referer || candidate.referrer || undefined };
  const [cookies, finalCookies] = await Promise.all([
    cookieHeaderFor(url, incognito, req && req.url === url ? req.cookie : undefined, capture),
    finalUrl && (refresh?.session || !sameOrigin(url, finalUrl))
      ? cookieHeaderFor(finalUrl, incognito, req && req.url === finalUrl ? req.cookie : undefined, capture)
      : Promise.resolve(undefined),
  ]);
  const headers: Record<string, string> = {};
  if (req?.origin) headers.Origin = req.origin;
  const msg: DownloadRequest = {
    type: 'download',
    url,
    ...(finalUrl ? { finalUrl } : {}),
    ...(req?.referer || candidate.referrer ? { referrer: req?.referer || candidate.referrer } : {}),
    ...(candidate.pageUrl ? { pageUrl: candidate.pageUrl } : {}),
    ...(candidate.filename ? { filename: candidate.filename } : {}),
    ...(candidate.fileSize && candidate.fileSize > 0 ? { fileSize: candidate.fileSize } : {}),
    ...(candidate.mime ? { mime: candidate.mime } : {}),
    method: 'GET',
    ...(Object.keys(headers).length ? { headers } : {}),
    cookies,
    ...(finalCookies !== undefined ? { finalUrlCookies: finalCookies } : {}),
    userAgent: userAgent(),
    incognito,
    source: 'capture',
    holdToCapture: holdsToCapture(st.settings),
  };
  try {
    // The app opens no dialog after the deadline: the browser has the file by then.
    const deadline = Date.now() + CAPTURE_TIMEOUT_MS - CAPTURE_DEADLINE_MARGIN_MS;
    if (refresh?.session) {
      const { token, browserClaim } = refresh.session;
      const reply = await native.request({ ...msg, pageUrl: candidate.pageUrl ?? req?.referer, deadline, type: 'refreshDownload', token, browserClaim }, { noLaunch: true, timeoutMs: CAPTURE_TIMEOUT_MS });
      return reply.accepted === true;
    }
    const reply = await native.request({ ...msg, deadline, type: 'download' }, { timeoutMs: CAPTURE_TIMEOUT_MS });
    lastCapture.deliveredMs = performance.now() - t0;
    lastCapture.result = reply.accepted === true ? 'handed off' : 'declined by app';
    return reply.accepted === true;
  } catch (e) {
    const err = e as NativeError;
    lastCapture.deliveredMs = performance.now() - t0;
    lastCapture.result = `fail-open: ${err.code}`;
    console.warn('[prism] hand-off failed, letting the browser download:', err.code);
    showUnreachable(true, t('downloadKept', err.code));
    return false;
  }
}

async function cancelAndErase(id: number): Promise<void> {
  try {
    await api.downloads.cancel(id);
  } catch {
    /* already gone */
  }
  try {
    await api.downloads.erase({ id });
  } catch {
    /* ignore */
  }
}

// ---- Chromium -------------------------------------------------------------

async function onDetermining(item: chrome.downloads.DownloadItem, suggest: (s?: chrome.downloads.FilenameSuggestion) => void): Promise<void> {
  let released = false;
  const release = () => {
    if (released) return;
    released = true;
    try {
      suggest();
    } catch {
      /* the download may be gone already */
    }
  };
  try {
    if (item.byExtensionId && item.byExtensionId === api.runtime.id) return release();
    const req = requestForDownload(item.url, item.finalUrl);
    const tab = await tabInfo(req?.tabId);
    const pageUrl = tab?.url && /^https?:/i.test(tab.url) ? tab.url : item.referrer || undefined;
    const size = item.totalBytes > 0 ? item.totalBytes : item.fileSize > 0 ? item.fileSize : undefined;
    const filename = basename(item.filename) || filenameFromUrl(item.finalUrl || item.url) || undefined;
    const accepted = await maybeHandOff({
      candidate: {
        url: item.url,
        finalUrl: item.finalUrl,
        ...(filename ? { filename } : {}),
        ...(item.mime ? { mime: item.mime } : {}),
        ...(size ? { fileSize: size } : {}),
        ...(pageUrl ? { pageUrl } : {}),
        ...(item.referrer ? { referrer: item.referrer } : {}),
        ...(req?.method ? { method: req.method } : {}),
      },
      ...(req ? { req } : {}),
      incognito: item.incognito,
    });
    if (!accepted) return release();
    // Cancel before releasing so no Save-As dialog ever appears.
    await cancelAndErase(item.id);
    release();
  } catch (e) {
    console.error('[prism] capture error', e);
    release();
  }
}

export function initChromiumCapture(): boolean {
  const ev = api.downloads.onDeterminingFilename;
  if (!ev) return false;
  ev.addListener((item, suggest) => {
    void onDetermining(item, suggest);
    return true; // async suggest
  });
  return true;
}

// ---- Firefox --------------------------------------------------------------

/**
 * Addresses whose response the webRequest path asked the app about (accepted or not), so the
 * download Firefox makes of a declined one isn't offered to the app a second time.
 */
const decidedOnHeaders = new Map<string, number>();

function markDecided(urls: Array<string | undefined>): void {
  const now = Date.now();
  for (const [k, t] of decidedOnHeaders) if (now - t > 30_000) decidedOnHeaders.delete(k);
  for (const u of urls) if (u) decidedOnHeaders.set(u, now);
}

function wasDecided(url: string): boolean {
  const t = decidedOnHeaders.get(url);
  return t !== undefined && Date.now() - t <= 30_000;
}

/**
 * The app took a download Firefox had already started. Cancel it; one that finished meanwhile
 * keeps its file when cancelled (Firefox: "already complete"), so that file is removed, or both
 * the browser and Prism would end up with a copy (#371).
 */
async function dropBrowserCopy(id: number): Promise<void> {
  try {
    await api.downloads.cancel(id);
  } catch {
    try {
      const [item] = await api.downloads.search({ id });
      if (item?.state === 'complete') await api.downloads.removeFile(id);
    } catch {
      /* gone already */
    }
  }
  try {
    await api.downloads.erase({ id });
  } catch {
    /* ignore */
  }
}

type FirefoxHeadersDetails = chrome.webRequest.OnHeadersReceivedDetails & { incognito?: boolean; documentUrl?: string; originUrl?: string };

/** Firefox's blocking `onHeadersReceived`: holds a response Firefox would save until the app answers. */
export function onFirefoxHeaders(d: FirefoxHeadersDetails): chrome.webRequest.BlockingResponse | Promise<chrome.webRequest.BlockingResponse> {
  if (d.statusCode !== 200 || d.method !== 'GET') return {};
  const h = (n: string) => d.responseHeaders?.find((x) => x.name.toLowerCase() === n)?.value;
  const cd = h('content-disposition');
  const type = h('content-type');
  // What Firefox shows in the tab goes on at once; a download made of it is left to onCreated.
  if (!savedByFirefox(cd, type)) return {};
  const len = Number(h('content-length'));
  const exact = requestById(d.requestId);
  const req = exact ?? requestByUrl(d.url);
  const filename = filenameFromContentDisposition(cd) || filenameFromUrl(d.url) || undefined;
  const pageUrl = d.documentUrl || d.originUrl;
  return maybeHandOff({
    candidate: {
      url: req?.originalUrl ?? d.url,
      finalUrl: d.url,
      ...(filename ? { filename } : {}),
      ...(type ? { mime: type.split(';')[0]!.trim() } : {}),
      ...(len > 0 ? { fileSize: len } : {}),
      ...(pageUrl ? { pageUrl } : {}),
      ...(req?.referer ? { referrer: req.referer } : {}),
      method: d.method,
    },
    ...(req ? { req } : {}),
    incognito: !!d.incognito,
    exactRequest: !!exact,
    onAsk: () => markDecided([d.url, req?.originalUrl]),
  }).then(
    (accepted) => (accepted ? { cancel: true } : {}),
    (e: unknown) => {
      console.error('[prism] capture error', e);
      return {}; // fail open: the browser saves it
    },
  );
}

/** Firefox's `downloads.onCreated`: a download the header check didn't cover. */
export async function onFirefoxDownload(item: chrome.downloads.DownloadItem): Promise<void> {
  if (item.state !== 'in_progress' || wasDecided(item.url)) return;
  if (item.byExtensionId && item.byExtensionId === api.runtime.id) return;
  const req = requestByUrl(item.url);
  const filename = basename(item.filename) || filenameFromUrl(item.url) || undefined;
  const size = item.totalBytes > 0 ? item.totalBytes : undefined;
  const accepted = await maybeHandOff({
    candidate: {
      url: req?.originalUrl ?? item.url,
      finalUrl: item.url,
      ...(filename ? { filename } : {}),
      ...(item.mime ? { mime: item.mime } : {}),
      ...(size ? { fileSize: size } : {}),
      ...(item.referrer ? { referrer: item.referrer, pageUrl: item.referrer } : {}),
      ...(req?.method ? { method: req.method } : {}),
    },
    ...(req ? { req } : {}),
    incognito: item.incognito,
  });
  if (accepted) await dropBrowserCopy(item.id);
}

export function initFirefoxCapture(): void {
  api.webRequest.onHeadersReceived.addListener(
    onFirefoxHeaders as unknown as (d: chrome.webRequest.OnHeadersReceivedDetails) => chrome.webRequest.BlockingResponse | undefined,
    { urls: ['<all_urls>'], types: ['main_frame', 'sub_frame'] as chrome.webRequest.ResourceType[] },
    ['blocking', 'responseHeaders'] as chrome.webRequest.OnHeadersReceivedOptions[],
  );
  api.downloads.onCreated.addListener((item) => {
    onFirefoxDownload(item).catch((e) => console.error('[prism] capture error', e));
  });
}
