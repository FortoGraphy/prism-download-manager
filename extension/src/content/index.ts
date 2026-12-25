/** Content script (all frames, document_start): bypass modifier + video button. */
import { api } from '../shared/api';
import { MOVABLE_KEY, POSITIONS_KEY, normalizeSpots, siteHost, spotFor, withSpot } from '../shared/button-position';
import { setLanguage, t } from '../shared/i18n';
import { isExcluded } from '../shared/rules';
import { STATE_KEY, normalizeState } from '../shared/settings';
import type { DownloadToastMessage } from '../shared/toast';
import { initBypass, setBypassKey } from './bypass';
import { DownloadToast } from './toast';
import { VideoButton } from './video-button';

declare global {
  interface Window {
    __prismContentLoaded?: boolean;
  }
}

if (!window.__prismContentLoaded) {
  window.__prismContentLoaded = true;
  initBypass();
  const button = new VideoButton();
  const toast = new DownloadToast();

  const apply = (raw: unknown) => {
    const st = normalizeState(raw);
    setLanguage(st.language);
    button.refreshLanguage();
    setBypassKey(st.settings.bypassKey);
    button.setVideoSites(st.settings.videoSites);
    button.setStyle(st.settings.videoButtonStyle);
    const enable = () => button.setEnabled(st.settings.showVideoButton && !isExcluded([location.href], st.settings.excludedSites));
    if (document.documentElement) enable();
    else document.addEventListener('DOMContentLoaded', enable, { once: true });
  };

  // "Let me move the video button" (#366): the place is kept for the top-level page's site.
  const site = siteHost(location);
  let movable = false;
  const applyMovable = (on: unknown, spots: unknown) => {
    movable = on === true;
    button.setMovable(movable, movable ? spotFor(normalizeSpots(spots), site) : null);
  };
  button.onMoved((spot) => {
    if (!movable) return;
    // Read right before writing, so a place stored meanwhile for another site is kept.
    api.storage.local
      .get(POSITIONS_KEY)
      .then((r) => api.storage.local.set({ [POSITIONS_KEY]: withSpot(normalizeSpots(r[POSITIONS_KEY]), site, spot, Date.now()) }))
      .catch(() => {});
  });

  api.storage.local
    .get([STATE_KEY, MOVABLE_KEY])
    .then(async (r) => {
      apply(r[STATE_KEY]);
      if (r[MOVABLE_KEY] === true) applyMovable(true, (await api.storage.local.get(POSITIONS_KEY))[POSITIONS_KEY]);
    })
    .catch(() => apply(undefined));
  api.storage.onChanged.addListener((changes, area) => {
    if (area !== 'local') return;
    if (changes[STATE_KEY]) apply(changes[STATE_KEY].newValue);
    if (changes[MOVABLE_KEY] || (movable && changes[POSITIONS_KEY])) {
      const on = changes[MOVABLE_KEY] ? changes[MOVABLE_KEY].newValue : movable;
      if (on !== true) applyMovable(false, undefined);
      else if (changes[POSITIONS_KEY]) applyMovable(true, changes[POSITIONS_KEY].newValue);
      else void api.storage.local.get(POSITIONS_KEY).then((r) => applyMovable(true, r[POSITIONS_KEY]));
    }
  });
  // Context menu "Download with Prism" on a video that has no downloadable URL (blob:).
  // Finished-download toast from the background watcher: the action delegate opens Prism.
  api.runtime.onMessage.addListener((msg: { kind?: string } | undefined, _sender, sendResponse) => {
    if (msg?.kind === 'downloadToast') {
      toast.show(msg as DownloadToastMessage, {
        action: {
          label: t('openPrism'),
          run: () => void api.runtime.sendMessage({ kind: 'toastOpen' }).catch(() => {}),
        },
      });
      sendResponse({ ok: true });
      return false;
    }
    if (msg?.kind !== 'showVideoMenu') return false;
    sendResponse({ ok: button.openForContextMenu() });
    return false;
  });
}
