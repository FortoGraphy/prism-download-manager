/**
 * Background entry (Chromium service worker / Firefox event page).
 * All listeners are registered synchronously at top level.
 */
import { IS_FIREFOX, api } from '../shared/api';
import type { NativeError } from '../shared/correlator';
import type { ActionResult, InternalMessage, PopupState } from '../shared/messages';
import { streamRowCount, visibleMedia } from '../shared/media';
import { initLanguage, onLanguageChange } from '../shared/i18n';
import { PROTOCOL_VERSION } from '../shared/protocol';
import { normalizeHost, normalizeSettings } from '../shared/settings';
import { reflectConnection, setTabCount } from './badge';
import { bypass, initChromiumCapture, initFirefoxCapture, lastCapture } from './capture';
import { collectAndSend } from './collect';
import { EXTENSION_VERSION, actionTimeout, detectBrowser, tabInfo, userAgent } from './context';
import { createMenus, handleMenuClick, initMenus, sendSingleLink } from './menus';
import { native } from './native';
import { initRequestTracking } from './requests';
import { syncInlineMediaRule } from './inline-rule';
import { clearTab, getTabMedia, getTabSubtitles, initSniffer, onTabMediaChanged } from './sniffer';
import { applyAppSettings, getConnection, getState, markConnected, markFailure, onConnectionChange, updateState } from './state';
import { isAllowedSender } from './sender';
import { downloadMedia, downloadSubtitle, sendVideo, videoOptions } from './video';

export { isAllowedSender };

// ---- wiring -------------------------------------------------------------------

native.onResult((ok, err, reply) => {
  if (ok) {
    const app = reply?.app as { version?: string } | undefined;
    markConnected(app?.version);
  } else if (err) {
    markFailure(err);
  }
});
onConnectionChange(reflectConnection);
onLanguageChange(() => {
  void createMenus();
  reflectConnection(getConnection());
});
void initLanguage();

initRequestTracking();
initSniffer();
// An open popup follows the page: streams arriving while it's open, a navigation clearing the list.
onTabMediaChanged((tabId) => {
  api.runtime.sendMessage({ kind: 'mediaChanged', tabId }).catch(() => {});
});
if (IS_FIREFOX) initFirefoxCapture();
else initChromiumCapture();
void getState().then((st) => syncInlineMediaRule(st));
initMenus();

// ---- hello / watchdog -----------------------------------------------------------

let installTypeOnce: Promise<string | undefined> | undefined;
/** `management.getSelf()` needs no permission (Chromium and Firefox). */
function installType(): Promise<string | undefined> {
  installTypeOnce ??= Promise.resolve()
    .then(() => api.management?.getSelf?.())
    .then((self) => self?.installType, () => undefined);
  return installTypeOnce;
}

async function hello(noLaunch = true, forceSettings = false): Promise<void> {
  const kind = await installType();
  const reply = await native.request(
    { type: 'hello', protocol: PROTOCOL_VERSION, version: EXTENSION_VERSION, browser: detectBrowser(), userAgent: userAgent(), ...(kind ? { installType: kind } : {}) },
    { noLaunch, timeoutMs: noLaunch ? 4000 : 12000 },
  );
  await applyAppSettings(reply.settings, reply.app?.version, forceSettings, reply.language);
}

function helloQuietly(): void {
  hello().catch((e: NativeError) => console.debug('[prism] hello failed:', e.code, e.message));
}

api.runtime.onInstalled.addListener(() => {
  void createMenus();
  helloQuietly();
});
api.runtime.onStartup.addListener(() => {
  void createMenus();
  helloQuietly();
});
api.alarms?.create('prism-watchdog', { periodInMinutes: 1 });
api.alarms?.onAlarm.addListener((a) => {
  if (a.name === 'prism-watchdog') helloQuietly();
});
// Worker (re)start: open the port right away so the first capture is warm.
helloQuietly();

// ---- internal messages ------------------------------------------------------------

async function handle(msg: InternalMessage, sender: chrome.runtime.MessageSender): Promise<unknown> {
  switch (msg.kind) {
    case 'bypass':
      bypass.record(msg.url, Date.now());
      return { ok: true };
    case 'videoOptions':
      return videoOptions(msg, sender.tab, sender.frameId);
    case 'videoDownload':
      await sendVideo(msg.pageUrl, msg.title, msg.option, sender.tab);
      return { ok: true } satisfies ActionResult;
    case 'downloadSubtitle':
      await downloadSubtitle(msg.pageUrl, msg.title, msg.subtitle, sender.tab);
      return { ok: true } satisfies ActionResult;
    case 'popupState': {
      const [state, media, tab] = await Promise.all([getState(), getTabMedia(msg.tabId), tabInfo(msg.tabId)]);
      const visible = visibleMedia(media);
      const subtitles = getTabSubtitles(msg.tabId);
      const tabHost = tab?.url && /^https?:/i.test(tab.url) ? normalizeHost(tab.url) : '';
      setTabCount(msg.tabId, streamRowCount(media));
      return {
        connection: getConnection(),
        media: visible,
        ...(subtitles.length ? { subtitles } : {}),
        state,
        ...(tab?.url ? { tabUrl: tab.url } : {}),
        ...(tabHost ? { tabHost } : {}),
      } satisfies PopupState;
    }
    case 'refreshStatus':
      try {
        const r = await native.request({ type: 'status' }, { noLaunch: true, timeoutMs: 2500 });
        markConnected(r.app?.version);
        // Also refresh settings in the background.
        helloQuietly();
      } catch {
        /* state already updated by onResult */
      }
      return getConnection();
    case 'downloadMedia':
      await downloadMedia(msg.tabId, msg.key);
      return { ok: true } satisfies ActionResult;
    case 'clearMedia':
      clearTab(msg.tabId);
      return { ok: true } satisfies ActionResult;
    case 'collect': {
      const count = await collectAndSend(msg.tabId, msg.mode, msg.frameId);
      return { ok: true, count } satisfies ActionResult;
    }
    case 'setPaused': {
      const next = await updateState({ paused: msg.paused });
      await syncInlineMediaRule(next);
      return { ok: true };
    }
    case 'pauseSite': {
      const host = normalizeHost(msg.host);
      if (!host) return { ok: false, error: 'invalid host' };
      const cur = await getState();
      const set = new Set(cur.pausedSites ?? []);
      if (msg.paused) set.add(host);
      else set.delete(host);
      const next = await updateState({ pausedSites: [...set] });
      await syncInlineMediaRule(next);
      return { ok: true, state: next };
    }
    case 'setExtPrefs': {
      const patch: Partial<import('../shared/settings').StoredState> = {};
      if (typeof msg.probeAllSites === 'boolean') patch.probeAllSites = msg.probeAllSites;
      if (typeof msg.captureInlineMedia === 'boolean') patch.captureInlineMedia = msg.captureInlineMedia;
      if (typeof msg.sendCookiesOnClick === 'boolean') patch.sendCookiesOnClick = msg.sendCookiesOnClick;
      const next = await updateState(patch);
      await syncInlineMediaRule(next);
      return { ok: true, state: next };
    }
    case 'openApp':
      await native.request({ type: 'open', page: msg.page ?? 'main' }, { timeoutMs: 12000 });
      return { ok: true };
    case 'syncSettings':
      await hello(false, true);
      return { ok: true, state: await getState() };
    case 'saveSettings': {
      const next = await updateState({ settings: normalizeSettings(msg.settings), settingsSource: 'local' });
      await syncInlineMediaRule(next);
      return { ok: true, state: next };
    }
    default:
      return { ok: false, error: 'unknown message' };
  }
}

api.runtime.onMessage.addListener((msg: InternalMessage, sender, sendResponse) => {
  if (!msg || typeof msg !== 'object' || !('kind' in msg)) return false;
  // Our own broadcast to the popup (Firefox delivers it to the background page too).
  if ((msg as { kind?: string }).kind === 'mediaChanged') return false;
  if (!isAllowedSender(msg.kind, sender, api.runtime.id, api.runtime.getURL(''))) {
    sendResponse({ ok: false, error: 'unauthorized sender' } satisfies ActionResult);
    return false;
  }
  handle(msg, sender).then(
    (r) => sendResponse(r),
    (e: Error & { code?: string }) => sendResponse({ ok: false, error: e.message, code: e.code } satisfies ActionResult & { code?: string }),
  );
  return true;
});

// ---- debugging / e2e hooks (service worker global) ------------------------------------
Object.assign(globalThis, {
  __prism: {
    native,
    lastCapture,
    bypass,
    getConnection,
    getTabMedia,
    collectAndSend,
    sendSingleLink,
    handleMenuClick,
    hello,
    actionTimeout,
  },
});
