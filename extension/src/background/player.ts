/** Matches what a page's player plays to the media the browser really received for it. */
import { type MediaItem, mediaKey } from '../shared/media';

/**
 * A player address (`/get_video/<id>`) that only redirects to the file. It answers other clients with a check page, so
 * sending it to the app fails with "This site lets only a web browser download the file".
 */
export const playerEndpoint = (url: string): boolean =>
  /^https:\/\/[^/]+\/(?:[a-z]{2}(?:-[a-z]{2})?\/)?get_video\//i.test(url);

/**
 * One file seen under several addresses: a player that asks again gets a newly signed link each
 * time. Only when every candidate has the same known size and type; otherwise nobody can tell
 * which one is playing.
 */
function sameFile(items: MediaItem[]): MediaItem | undefined {
  const [first, ...rest] = items;
  if (!first || !rest.length) return first;
  if (!first.size || rest.some((m) => m.size !== first.size || m.mime !== first.mime || m.kind !== first.kind)) return undefined;
  // The latest link is the last to expire.
  return items.reduce((a, b) => (b.ts >= a.ts ? b : a));
}

/** The detected media behind `src`, or undefined when there is none or it is ambiguous. */
export function playingMedia(items: MediaItem[], src: string): MediaItem | undefined {
  const url = src.split('#')[0];
  if (!url) return undefined;
  const direct = items.find((m) => m.url.split('#')[0] === url);
  if (direct) return direct;
  const redirected = items.filter((m) => m.originalUrl?.split('#')[0] === url);
  if (redirected.length || !playerEndpoint(url)) return sameFile(redirected);
  // Ignore only byte-range markers. Keep signatures and quality selectors intact.
  const key = mediaKey(url);
  return sameFile(items.filter((m) => m.originalUrl && mediaKey(m.originalUrl) === key));
}
