import { pickBestDeclared } from '../shared/declared';
import { dedupeResignedLoads } from '../shared/media-match';
import { t } from '../shared/i18n';
/** Floating video button + popup media actions. */
import type { NativeError } from '../shared/correlator';
import {
  type ElementSource,
  type MediaItem,
  elementMedia,
  mediaDetail,
  mediaKey,
  mediaLabel,
  visibleMedia,
} from '../shared/media';
import type { VideoOption, VideoOptionsResult } from '../shared/messages';
import type { DownloadRequest, VideoRequest, VideoStream } from '../shared/protocol';
import { isExcluded, isVideoSite, locksAccount } from '../shared/rules';
import { type SubtitleItem, mergeSubtitles } from '../shared/subtitles';
import { bestTitle } from '../shared/titles';
import { variantOptions } from '../shared/variants';
import { actionTimeout, cookieHeaderFor, tabInfo, userAgent } from './context';
import { native } from './native';
import { requestByUrl } from './requests';
import { getTabMedia, getTabSubtitles, matchRangedForPlayer } from './sniffer';
import { getState } from './state';

export function streamOf(m: MediaItem): VideoStream {
  return {
    url: m.url,
    kind: m.streamKind,
    ...(m.mime ? { mime: m.mime } : {}),
    ...(m.size ? { size: m.size } : {}),
    ...(m.quality ? { quality: m.quality } : {}),
    ...(m.headers ? { headers: m.headers } : {}),
  };
}

const rank = (m: MediaItem) => (m.kind === 'hls' || m.kind === 'dash' ? 0 : m.kind === 'video' ? 1 : 2);

const option = (m: MediaItem, group: VideoOption['group']): VideoOption => ({
  id: `s:${m.key}`,
  label: mediaLabel(m),
  detail: mediaDetail(m),
  group,
  stream: streamOf(m),
  ...(m.drm ? { drm: true } : {}),
});

/** At most this many manifests are read for their qualities per menu, each for at most this long. */
const EXPAND_MAX = 4;
const EXPAND_TIMEOUT_MS = 3000;
/** Timeout when probing a non-priority site (keeps the menu responsive when yt-dlp has no extractor). */
const GENERIC_PROBE_TIMEOUT_MS = 25_000;
const PRIORITY_PROBE_TIMEOUT_MS = 60_000;

/**
 * Expand a sniffed HLS/DASH manifest into its declared quality variants via the app.
 * On any failure (timeout, older app, live/DRM), keep the single entry.
 */
async function expandStream(
  m: MediaItem,
  group: VideoOption['group'],
  pageUrl: string,
  incognito: boolean,
  allowAccountLock = false,
): Promise<VideoOption[]> {
  const base = option(m, group);
  if (m.drm) return [base];
  if (m.kind !== 'hls' && m.kind !== 'dash') return [base];
  try {
    const reply = await native.request(
      {
        type: 'probeStream',
        url: m.url,
        kind: m.kind,
        ...(m.headers ? { headers: m.headers } : {}),
        // Opening the menu is not picking this stream: no SameSite=Strict cookie cross-site.
        cookies: await cookieHeaderFor(m.url, incognito, m.sentCookie, {
          initiator: m.frameUrl ?? m.headers?.Referer,
        }, pageUrl, allowAccountLock),
        pageUrl,
        userAgent: userAgent(),
      },
      { timeoutMs: EXPAND_TIMEOUT_MS },
    );
    return variantOptions(base, m.kind, reply.variants ?? []) ?? [base];
  } catch {
    return [base];
  }
}

function noticeFor(err: NativeError): string {
  switch (err.code) {
    case 'host_missing':
    case 'host_forbidden':
      return t('videoIntegrationMissing');
    case 'app_not_running':
    case 'app_unreachable':
      return t('videoPrismNotRunning');
    case 'timeout':
      return t('videoProbeTimeout');
    case 'not_a_video_page':
      return err.message;
    default:
      console.debug('[prism] probeVideo failed:', err.message);
      if (/couldn't read the cookies/i.test(err.message)) {
        return t('videoCookiesFailed');
      }
      if (/sign in|log in|logged-in|login required|private/i.test(err.message)) {
        return t('videoLoginRequired');
      }
      if (err.code === 'app_error' && !/yt-dlp/i.test(err.message) && err.message.length < 200) return err.message;
      return t('videoFormatsFailed');
  }
}

async function probePageFormats(
  pageUrl: string,
  incognito: boolean,
  timeoutMs: number,
  sentCookie?: string,
  allowAccountLock = false,
): Promise<{ result?: VideoOptionsResult; error?: NativeError }> {
  try {
    const sent = sentCookie ?? requestByUrl(pageUrl)?.cookie;
    const reply = await native.request(
      {
        type: 'probeVideo',
        pageUrl,
        cookies: await cookieHeaderFor(pageUrl, incognito, sent, undefined, pageUrl, allowAccountLock),
        userAgent: userAgent(),
      },
      { timeoutMs },
    );
    const options: VideoOption[] = (reply.formats ?? []).map((f) => ({
      id: `fmt:${f.id}`,
      label: f.label,
      group: f.kind === 'audio' ? 'audio' : 'video',
      formatId: f.id,
      ...(f.note ? { detail: f.note } : {}),
    }));
    if (options.length) {
      return {
        result: {
          source: 'probe',
          pageUrl,
          ...(reply.title ? { title: reply.title } : {}),
          options,
        },
      };
    }
    return {};
  } catch (e) {
    return { error: e as NativeError };
  }
}

export async function videoOptions(
  msg: {
    pageUrl: string;
    title: string;
    sources?: ElementSource[];
    postUrl?: string;
    declared?: import('../shared/declared').DeclaredVideoCandidate[];
    subs?: SubtitleItem[];
    duration?: number;
    height?: number;
    isAudio?: boolean;
  },
  tab: chrome.tabs.Tab | undefined,
  frameId?: number,
): Promise<VideoOptionsResult> {
  const st = await getState();
  // "Never capture on these sites" covers the video button too: no yt-dlp, no manifests, no cookies.
  if (isExcluded([msg.pageUrl, msg.postUrl, tab?.url], st.settings.excludedSites)) {
    return { source: 'sniffed', options: [], notice: t('videoSiteExcluded') };
  }
  if (st.pausedSites?.length && isExcluded([msg.pageUrl, msg.postUrl, tab?.url], st.pausedSites)) {
    return { source: 'sniffed', options: [], notice: t('sitePausedNotice') };
  }

  const incognito = !!tab?.incognito;
  const allowAccountLock = st.sendCookiesOnClick === true;
  const tabId = tab?.id;
  const subtitles =
    tabId !== undefined
      ? mergeSubtitles(msg.subs ?? [], getTabSubtitles(tabId), msg.pageUrl)
      : mergeSubtitles(msg.subs ?? [], [], msg.pageUrl);
  const subsField = subtitles.length ? { subtitles } : {};

  let notice: string | undefined;
  const isPrioritySite =
    isVideoSite(msg.pageUrl, st.settings.videoSites) || isVideoSite(tab?.url, st.settings.videoSites);

  // 1. Priority video sites: probe immediately (postUrl on feeds).
  if (isPrioritySite) {
    const pageUrl =
      msg.postUrl && isVideoSite(msg.postUrl, st.settings.videoSites)
        ? msg.postUrl
        : isVideoSite(msg.pageUrl, st.settings.videoSites)
          ? msg.pageUrl
          : tab!.url!;
    const probed = await probePageFormats(pageUrl, incognito, PRIORITY_PROBE_TIMEOUT_MS, undefined, allowAccountLock);
    if (probed.result) return { ...probed.result, ...subsField };
    if (probed.error) notice = noticeFor(probed.error);
    else notice = t('videoNoFormats');
  } else if (st.probeAllSites !== false && /^https?:/i.test(msg.pageUrl) && !locksAccount(msg.pageUrl, tab?.url)) {
    // 2. All other non-excluded sites: try yt-dlp too (no longer restricted to 28 domains!),
    // with a shorter timeout so unrecognized pages fall back briskly to sniffed/declared media.
    const targetUrl = msg.postUrl && /^https?:/i.test(msg.postUrl) ? msg.postUrl : msg.pageUrl;
    const probed = await probePageFormats(targetUrl, incognito, GENERIC_PROBE_TIMEOUT_MS, undefined, allowAccountLock);
    if (probed.result) return { ...probed.result, ...subsField };
    // Avoid failing hard on transport errors or unsupported sites: fall through to declared + sniffed.
    if (
      probed.error &&
      (probed.error.code === 'host_missing' ||
        probed.error.code === 'host_forbidden' ||
        probed.error.code === 'app_not_running' ||
        probed.error.code === 'app_unreachable')
    ) {
      notice = noticeFor(probed.error);
    }
  }

  // 3. Declared-video fallback (JSON-LD VideoObject, og:video, twitter:player) when page probe didn't find formats.
  const bestDeclared = pickBestDeclared(msg.declared ?? []);
  if (
    bestDeclared &&
    bestDeclared.url !== msg.pageUrl &&
    !isExcluded([bestDeclared.url], st.settings.excludedSites)
  ) {
    if (!bestDeclared.isDirect) {
      const declaredProbe = await probePageFormats(bestDeclared.url, incognito, GENERIC_PROBE_TIMEOUT_MS, undefined, allowAccountLock);
      if (declaredProbe.result) {
        return {
          ...declaredProbe.result,
          ...(bestDeclared.title && !declaredProbe.result.title ? { title: bestDeclared.title } : {}),
          ...subsField,
        };
      }
    }
  }

  // 4. Sniffed streams, element sources, and ranged/MSE MP4 header correlation.
  const media = tabId !== undefined ? visibleMedia(await getTabMedia(tabId)) : [];
  const own = elementMedia(msg.sources ?? [], media, msg.pageUrl);
  const ownKeys = new Set(own.map((m) => m.key));

  // If the hovered player plays from blob:/MSE and has no direct element source, inspect ranged MP4 headers.
  let rangedMatch: MediaItem | undefined;
  if (!own.length && tabId !== undefined && typeof matchRangedForPlayer === 'function') {
    rangedMatch = await matchRangedForPlayer(
      tabId,
      { duration: msg.duration, height: msg.height, isAudio: msg.isAudio },
      msg.pageUrl,
      frameId,
    );
    if (rangedMatch) ownKeys.add(rangedMatch.key);
  }

  // Include declared direct stream if not already present.
  const extraDeclared: MediaItem[] = [];
  if (bestDeclared?.isDirect && !isExcluded([bestDeclared.url], st.settings.excludedSites)) {
    const isHls = /\.m3u8(?:[?#]|$)/i.test(bestDeclared.url);
    const isDash = /\.mpd(?:[?#]|$)/i.test(bestDeclared.url);
    const dItem: MediaItem = {
      key: bestDeclared.url,
      url: bestDeclared.url,
      kind: isHls ? 'hls' : isDash ? 'dash' : 'video',
      streamKind: isHls ? 'hls' : isDash ? 'dash' : 'direct',
      name: bestDeclared.title ?? 'video',
      headers: { Referer: msg.pageUrl },
      ts: Date.now(),
    };
    if (!media.some((m) => m.url === dItem.url) && !ownKeys.has(dItem.key)) {
      extraDeclared.push(dItem);
    }
  }

  const rest = dedupeResignedLoads(media.filter((m) => !ownKeys.has(m.key))).sort(
    (a, b) => rank(a) - rank(b) || (b.size ?? 0) - (a.size ?? 0),
  );

  let budget = EXPAND_MAX;
  const entries = (m: MediaItem, group: VideoOption['group']) =>
    (m.kind === 'hls' || m.kind === 'dash') &&
    !m.drm &&
    (!locksAccount(m.url, m.frameUrl, msg.pageUrl, tab?.url) || allowAccountLock) &&
    budget-- > 0
      ? expandStream(m, group, msg.pageUrl, incognito, allowAccountLock)
      : Promise.resolve([option(m, group)]);

  const primary = rangedMatch ? [...own, rangedMatch] : own;
  const expanded = await Promise.all([
    ...primary.map((m) => entries(m, 'element')),
    ...extraDeclared.map((m) => entries(m, 'stream')),
    ...rest.map((m) => entries(m, 'stream')),
  ]);
  const options = expanded.flat();
  return { source: 'sniffed', options, ...subsField, ...(notice ? { notice } : {}) };
}

export async function sendVideo(
  pageUrl: string,
  title: string,
  option: VideoOption,
  tab: chrome.tabs.Tab | undefined,
  sentCookie?: string,
): Promise<void> {
  const incognito = !!tab?.incognito;
  const allowAccountLock = (await getState()).sendCookiesOnClick === true;
  let stream = option.stream;
  let cookieSent = sentCookie;
  if (stream && tab?.id !== undefined && (!cookieSent || !stream.headers)) {
    const key = mediaKey(stream.url);
    const match = (await getTabMedia(tab.id)).find((m) => m.url === stream!.url || m.key === key);
    if (match) {
      if (!cookieSent && match.sentCookie) cookieSent = match.sentCookie;
      if (!stream.headers && match.headers) stream = { ...stream, headers: match.headers };
    }
  }
  if (!cookieSent && stream) cookieSent = requestByUrl(stream.url)?.cookie;
  const pageSent = requestByUrl(pageUrl)?.cookie;
  const msg: VideoRequest = option.formatId
    ? {
        type: 'video',
        pageUrl,
        title,
        formatId: option.formatId,
        formatLabel: option.label,
        streams: [],
        cookies: await cookieHeaderFor(pageUrl, incognito, pageSent, undefined, pageUrl, allowAccountLock),
        userAgent: userAgent(),
        incognito,
      }
    : {
        type: 'video',
        pageUrl,
        title,
        streams: stream ? [stream] : [],
        cookies: stream ? await cookieHeaderFor(stream.url, incognito, cookieSent, undefined, pageUrl, allowAccountLock) : '',
        userAgent: userAgent(),
        incognito,
      };
  const reply = await native.request(msg, { timeoutMs: actionTimeout() });
  if (reply.accepted === false) throw new Error(t('videoDeclined'));
}

/** Popup "Download" on a sniffed media item. */
export async function downloadMedia(tabId: number, key: string): Promise<void> {
  const tab = await tabInfo(tabId);
  const m = (await getTabMedia(tabId)).find((x) => x.key === key);
  if (!m) throw new Error(t('mediaGone'));
  const title = bestTitle(tab?.title, m.name) || tab?.title || m.name;
  await sendVideo(
    tab?.url ?? m.frameUrl ?? '',
    title,
    { id: `s:${m.key}`, label: mediaLabel(m), group: 'stream', stream: streamOf(m) },
    tab,
    m.sentCookie,
  );
}

/** Send a detected subtitle track as a regular Prism download (preserves Referer/Origin/cookies). */
export async function downloadSubtitle(
  pageUrl: string,
  title: string,
  sub: SubtitleItem,
  tab: chrome.tabs.Tab | undefined,
): Promise<void> {
  const incognito = !!tab?.incognito;
  const safeStem = (bestTitle(title) || 'subtitle').replace(/[<>:"/\\|?*\x00-\x1f]+/g, ' ').replace(/\s+/g, ' ').trim().slice(0, 120) || 'subtitle';
  const lang = sub.lang ? `.${sub.lang}` : '';
  const ext = /^[a-z0-9]{2,5}$/i.test(sub.ext || '') ? sub.ext.toLowerCase() : 'vtt';
  const headers: Record<string, string> = {};
  if (sub.origin) headers.Origin = sub.origin;
  const msg: DownloadRequest = {
    type: 'download',
    url: sub.url,
    filename: `${safeStem}${lang}.${ext}`,
    ...(sub.referer || pageUrl ? { referrer: sub.referer || pageUrl } : {}),
    ...(Object.keys(headers).length ? { headers } : {}),
    cookies: await cookieHeaderFor(sub.url, incognito, requestByUrl(sub.url)?.cookie, undefined, sub.referer || pageUrl, (await getState()).sendCookiesOnClick === true),
    userAgent: userAgent(),
    incognito,
    source: 'popup',
  };
  const reply = await native.request(msg, { timeoutMs: actionTimeout() });
  if (reply.accepted === false) throw new Error(t('videoDeclined'));
}
