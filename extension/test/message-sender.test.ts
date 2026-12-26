import { describe, expect, it } from 'vitest';
import { isAllowedSender } from '../src/background/sender';

const ownId = 'ext-id-123';
const extBase = `chrome-extension://${ownId}/`;
const tabSender = { id: ownId, tab: { id: 1 } as chrome.tabs.Tab, url: 'https://example.com/' } as chrome.runtime.MessageSender;
const popupSender = { id: ownId, url: `${extBase}popup.html` } as chrome.runtime.MessageSender;
// The options page opens in a tab (open_in_tab).
const optionsSender = { id: ownId, tab: { id: 2 } as chrome.tabs.Tab, url: `${extBase}options.html` } as chrome.runtime.MessageSender;

describe('isAllowedSender', () => {
  it('rejects privileged messages from content scripts in web pages', () => {
    for (const kind of ['popupState', 'refreshStatus', 'progress', 'downloadMedia', 'collect', 'setPaused', 'openApp', 'syncSettings', 'saveSettings'] as const) {
      expect(isAllowedSender(kind, tabSender, ownId, extBase)).toBe(false);
      expect(isAllowedSender(kind, popupSender, ownId, extBase)).toBe(true);
      expect(isAllowedSender(kind, optionsSender, ownId, extBase)).toBe(true);
    }
  });

  it('allows content-script messages from own extension tabs but rejects foreign extension ids', () => {
    for (const kind of ['bypass', 'videoOptions', 'videoDownload', 'toastOpen'] as const) {
      expect(isAllowedSender(kind, tabSender, ownId, extBase)).toBe(true);
      expect(isAllowedSender(kind, { ...tabSender, id: 'other-ext' }, ownId, extBase)).toBe(false);
    }
  });
});
