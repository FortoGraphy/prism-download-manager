/**
 * Single-image download from a popup preview tile. Same wire shape and cookie policy as the
 * "All images" collector (`collectAndSend`): one `batch` message, kind `images`, item fields
 * `url/referrer/filename/text?/cookies`, no header maps. The sniffer/capture path is untouched.
 */
import { type BatchItem, type BatchRequest } from '../shared/protocol';
import { filenameFromUrl } from '../shared/rules';

export interface SingleImageArgs {
  pageUrl: string;
  title: string;
  url: string;
  text?: string;
  userAgent: string;
  incognito: boolean;
}

/** Pure builder so the exact protocol payload stays unit-testable. Cookie filling happens in `sendSingleImage`. */
export function buildSingleImageBatch(a: SingleImageArgs): BatchRequest {
  const filename = filenameFromUrl(a.url);
  const item: BatchItem = {
    url: a.url,
    kind: 'image',
    referrer: a.pageUrl,
    ...(filename ? { filename } : {}),
    ...(a.text ? { text: a.text.replace(/\s+/g, ' ').trim().slice(0, 200) } : {}),
  };
  return { type: 'batch', kind: 'images', pageUrl: a.pageUrl, title: a.title, items: [item], userAgent: a.userAgent, incognito: a.incognito };
}

/**
 * Collect cookies with collection/menu semantics (no capture filtering: the user clicked a tile)
 * and hand the item to Prism. Returns the accepted count.
 */
export async function sendSingleImage(tabId: number, url: string, text?: string): Promise<number> {
  const [{ tabInfo, actionTimeout, userAgent, cookieCache }, { native }] = await Promise.all([import('./context'), import('./native')]);
  const tab = await tabInfo(tabId);
  if (!tab?.url) throw new Error('The page is gone.');
  const incognito = !!tab.incognito;
  const cookies = await cookieCache(incognito)(url);
  const msg = buildSingleImageBatch({ pageUrl: tab.url, title: tab.title ?? '', url, text, userAgent: userAgent(), incognito });
  msg.items[0]!.cookies = cookies || undefined;
  const reply = await native.request(msg, { timeoutMs: actionTimeout() });
  if (reply.accepted === false) throw new Error('Prism declined the image');
  return 1;
}
