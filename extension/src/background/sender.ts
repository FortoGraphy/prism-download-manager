import type { InternalMessage } from '../shared/messages';

/** What the content scripts in web pages send (the bypass key, the video button and toast action). */
const CONTENT_KINDS = new Set<InternalMessage['kind']>(['bypass', 'videoOptions', 'videoDownload', 'toastOpen']);

/**
 * Whether a `runtime.onMessage` caller may ask for `kind`. Only this extension; and anything beyond
 * the content scripts' own messages only from the extension's pages (popup, options), never from a
 * content script in a web page. The options page opens in a tab (`open_in_tab`), so a tab alone
 * doesn't decide it: the sender's URL does.
 */
export function isAllowedSender(
  kind: InternalMessage['kind'],
  sender: chrome.runtime.MessageSender,
  ownId: string | undefined,
  extBaseUrl: string,
): boolean {
  if (ownId && sender.id && sender.id !== ownId) return false;
  if (CONTENT_KINDS.has(kind)) return true;
  return typeof sender.url === 'string' && !!extBaseUrl && sender.url.startsWith(extBaseUrl);
}
