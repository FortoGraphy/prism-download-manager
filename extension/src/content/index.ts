/** Content script (all frames, document_start): bypass modifier + video button. */
import { api } from '../shared/api';
import { POSITIONS_KEY, effectiveOffset, normalizePositions, siteHost, withOffset } from '../shared/button-position';
import { isExcluded } from '../shared/rules';
import { STATE_KEY, normalizeState } from '../shared/settings';
import { initBypass, setBypassKey } from './bypass';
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

  const apply = (raw: unknown) => {
    const st = normalizeState(raw);
    setBypassKey(st.settings.bypassKey);
    button.setVideoSites(st.settings.videoSites);
    button.setStyle(st.settings.videoButtonStyle);
    const enable = () => button.setEnabled(st.settings.showVideoButton && !isExcluded([location.href], st.settings.excludedSites));
    if (document.documentElement) enable();
    else document.addEventListener('DOMContentLoaded', enable, { once: true });
  };

  // The saved position of this site (the top-level page's host, also inside an embedded player).
  const site = siteHost(location);
  const applyPositions = (raw: unknown) => button.setSavedOffset(site ? effectiveOffset(normalizePositions(raw), site) : null);
  button.onCommit((offset) => {
    if (!site) return;
    // Read right before writing, so a change made to another site meanwhile is not overwritten.
    api.storage.local
      .get(POSITIONS_KEY)
      .then((r) => {
        const cur = normalizePositions(r[POSITIONS_KEY]);
        const next = withOffset(cur, site, offset);
        return next === cur ? undefined : api.storage.local.set({ [POSITIONS_KEY]: next });
      })
      .catch(() => {});
  });

  api.storage.local
    .get([STATE_KEY, POSITIONS_KEY])
    .then((r) => {
      apply(r[STATE_KEY]);
      applyPositions(r[POSITIONS_KEY]);
    })
    .catch(() => apply(undefined));
  api.storage.onChanged.addListener((changes, area) => {
    if (area !== 'local') return;
    if (changes[STATE_KEY]) apply(changes[STATE_KEY].newValue);
    if (changes[POSITIONS_KEY]) applyPositions(changes[POSITIONS_KEY].newValue);
  });
  // Context menu "Download with Prism" on a video that has no downloadable URL (blob:).
  api.runtime.onMessage.addListener((msg: { kind?: string } | undefined, _sender, sendResponse) => {
    if (msg?.kind !== 'showVideoMenu') return false;
    sendResponse({ ok: button.openForContextMenu() });
    return false;
  });
}
