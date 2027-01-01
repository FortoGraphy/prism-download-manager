import { t } from '../shared/i18n';
/** Floating video button + popup media actions. */
import type { NativeError } from '../shared/correlator';
import { type ElementSource, type MediaItem, elementMedia, mediaDetail, mediaLabel, visibleMedia } from '../shared/media';
import type { VideoOption, VideoOptionsResult } from '../shared/messages';
import type { VideoRequest, VideoStream } from '../shared/protocol';
import { isExcluded, isVideoSite, locksAccount } from '../shared/rules';
import { variantOptions } from '../shared/variants';
import { bestTitle } from '../shared/titles';
import { actionTimeout, cookieHeaderFor, tabInfo, userAgent } from './context';
import { native } from './native';
import { playerEndpoint, playingMedia } from './player';
import { getTabMedia } from './sniffer';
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

const option = (m: MediaItem, group: VideoOption['group']): VideoOption => ({ id: `s:${m.key}`, label: mediaLabel(m), detail: mediaDetail(m), group, stream: streamOf(m) });

/** At most this many manifests are read for their qualities per menu, each for at most this long:
 *  the menu waits for them, and a slow or failing one keeps its single entry. */
const EXPAND_MAX = 4;
const EXPAND_TIMEOUT_MS = 3000;

/**
 * A sniffed HLS/DASH manifest is one request, but it can declare several qualities, of which the
 * player fetches one. The app reads the manifest and the menu lists them all; on any failure the
 * stream keeps its single entry.
 */
async function expandStream(m: MediaItem, group: VideoOption['group'], pageUrl: string, incognito: boolean): Promise<VideoOption[]> {
  const base = option(m, group);
  if (m.kind !== 'hls' && m.kind !== 'dash') return [base];
  try {
    const reply = await native.request(
      {
        type: 'probeStream',
        url: m.url,
        kind: m.kind,
        ...(m.headers ? { headers: m.headers } : {}),
        // Opening the menu is not picking this stream: as for a captured download, no SameSite=Strict
        // cookie unless the page that loaded the manifest is on the manifest's own host.
        cookies: await cookieHeaderFor(m.url, incognito, undefined, { initiator: m.frameUrl ?? m.headers?.Referer }),
        pageUrl,
        userAgent: userAgent(),
      },
      { timeoutMs: EXPAND_TIMEOUT_MS },
    );
    return variantOptions(base, m.kind, reply.variants ?? []) ?? [base];
  } catch {
    // Timeout, an older app without probeStream, or a manifest the app declined (live, DRM).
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
      // yt-dlp's own text is long and technical ("please report this issue…"): console only.
      console.debug('[prism] probeVideo failed:', err.message);
      if (/couldn't read the cookies/i.test(err.message)) {
        return t('videoCookiesFailed');
      }
      if (/sign in|log in|logged-in|login required|private/i.test(err.message)) {
        return t('videoLoginRequired');
      }
      // Prism 1.0.6+ already answers in plain words; older apps pass yt-dlp's text through.
      if (err.code === 'app_error' && !/yt-dlp/i.test(err.message) && err.message.length < 200) return err.message;
      return t('videoFormatsFailed');
  }
}

export async function videoOptions(
  msg: { pageUrl: string; title: string; sources?: ElementSource[]; postUrl?: string },
  tab: chrome.tabs.Tab | undefined,
): Promise<VideoOptionsResult> {
  const st = await getState();
  // "Never capture on these sites" covers the video button too: no yt-dlp, no manifests, no cookies.
  if (isExcluded([msg.pageUrl, msg.postUrl, tab?.url], st.settings.excludedSites)) {
    return { source: 'sniffed', options: [], notice: t('videoSiteExcluded') };
  }
  let notice: string | undefined;
  if (isVideoSite(msg.pageUrl, st.settings.videoSites) || isVideoSite(tab?.url, st.settings.videoSites)) {
    // On a feed / profile / listing the hovered post, not the page (which yt-dlp can't read or
    // reads as some other video).
    const pageUrl =
      msg.postUrl && isVideoSite(msg.postUrl, st.settings.videoSites) ? msg.postUrl : isVideoSite(msg.pageUrl, st.settings.videoSites) ? msg.pageUrl : tab!.url!;
    // Feeds and profiles of sites that read single posts only (LinkedIn, Instagram) are refused by
    // the app at once (`not_a_video_page`), without running yt-dlp.
    try {
      const reply = await native.request(
        { type: 'probeVideo', pageUrl, cookies: await cookieHeaderFor(pageUrl, !!tab?.incognito), userAgent: userAgent() },
        { timeoutMs: 60_000 },
      );
      const options: VideoOption[] = (reply.formats ?? []).map((f) => ({
        id: `fmt:${f.id}`,
        label: f.label,
        group: f.kind === 'audio' ? 'audio' : 'video',
        formatId: f.id,
        ...(f.note ? { detail: f.note } : {}),
      }));
      if (options.length) return { source: 'probe', pageUrl, ...(reply.title ? { title: reply.title } : {}), options };
      notice = t('videoNoFormats');
    } catch (e) {
      notice = noticeFor(e as NativeError);
    }
  }
  const media = tab?.id !== undefined ? visibleMedia(await getTabMedia(tab.id)) : [];
  // The hovered video first: on a feed the tab also holds other posts' and autoplaying ads'
  // streams, and the largest of those is rarely the one the user pointed at.
  const sources = (msg.sources ?? []).flatMap((s) => {
    const hit = playingMedia(media, s.url);
    // An address that only redirects isn't a file: without the media behind it there is nothing to offer.
    return hit ? [{ ...s, url: hit.url }] : playerEndpoint(s.url) ? [] : [s];
  });
  const own = elementMedia(sources, media, msg.pageUrl);
  const ownKeys = new Set(own.map((m) => m.key));
  const rest = media.filter((m) => !ownKeys.has(m.key)).sort((a, b) => rank(a) - rank(b) || (b.size ?? 0) - (a.size ?? 0));
  const incognito = !!tab?.incognito;
  let budget = EXPAND_MAX;
  const entries = (m: MediaItem, group: VideoOption['group']) =>
    (m.kind === 'hls' || m.kind === 'dash') && !locksAccount(m.url, m.frameUrl, msg.pageUrl, tab?.url) && budget-- > 0
      ? expandStream(m, group, msg.pageUrl, incognito) : Promise.resolve([option(m, group)]);
  const expanded = await Promise.all([...own.map((m) => entries(m, 'element')), ...rest.map((m) => entries(m, 'stream'))]);
  const options = expanded.flat();
  return { source: 'sniffed', options, ...(notice ? { notice } : {}) };
}

export async function sendVideo(pageUrl: string, title: string, option: VideoOption, tab: chrome.tabs.Tab | undefined): Promise<void> {
  const incognito = !!tab?.incognito;
  const msg: VideoRequest = option.formatId
    ? {
        type: 'video',
        pageUrl,
        title,
        formatId: option.formatId,
        formatLabel: option.label,
        streams: [],
        cookies: await cookieHeaderFor(pageUrl, incognito),
        userAgent: userAgent(),
        incognito,
      }
    : {
        type: 'video',
        pageUrl,
        title,
        streams: option.stream ? [option.stream] : [],
        cookies: option.stream ? await cookieHeaderFor(option.stream.url, incognito) : '',
        userAgent: userAgent(),
        incognito,
      };
  const reply = await native.request(msg, { timeoutMs: actionTimeout() });
  if (reply.accepted === false) throw new Error(t('videoDeclined'));
}

/**
 * The media the browser received for a page's `<video src>`, sent like the video button does. False
 * when the tab has none for it: the caller sends the address itself, unless it only redirects.
 */
export async function sendPlayingMedia(src: string, pageUrl: string, tab: chrome.tabs.Tab | undefined): Promise<boolean> {
  const hit = tab?.id === undefined ? undefined : playingMedia(visibleMedia(await getTabMedia(tab.id)), src);
  if (!hit) {
    if (playerEndpoint(src)) throw new Error(t('noStreams'));
    return false;
  }
  await sendVideo(pageUrl, bestTitle(tab?.title, hit.name) || hit.name, option(hit, 'element'), tab);
  return true;
}

/** Popup "Download" on a sniffed media item. */
export async function downloadMedia(tabId: number, key: string): Promise<void> {
  const tab = await tabInfo(tabId);
  const m = (await getTabMedia(tabId)).find((x) => x.key === key);
  if (!m) throw new Error(t('mediaGone'));
  // The tab's title without "(3) " and " | Facebook"; the stream's name when the tab names only the site (#321).
  const title = bestTitle(tab?.title, m.name) || tab?.title || m.name;
  await sendVideo(tab?.url ?? m.frameUrl ?? '', title, { id: `s:${m.key}`, label: mediaLabel(m), group: 'stream', stream: streamOf(m) }, tab);
}
