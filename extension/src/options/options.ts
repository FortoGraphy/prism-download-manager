import { initLanguage, localizeDocument, onLanguageChange, t } from '../shared/i18n';
import { IS_FIREFOX, api, sendInternal } from '../shared/api';
import { detectWindowBrowser, formatBrowserName } from '../shared/browser';
import { MOVABLE_KEY, POSITIONS_KEY, type SavedSpots, normalizeSpots, withoutSites } from '../shared/button-position';
import { prismMark } from '../shared/icons';
import type { ActionResult, BridgeInfo } from '../shared/messages';
import type { CaptureSettings } from '../shared/protocol';
import { DEFAULT_SETTINGS, STATE_KEY, type StoredState, normalizeState } from '../shared/settings';

localizeDocument();

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const form = $<HTMLFormElement>('form');
const status = $<HTMLSpanElement>('status');

$('mark').innerHTML = prismMark(40);

function setStatus(text: string, kind: '' | 'ok' | 'bad' = ''): void {
  status.textContent = text;
  status.className = `muted small ${kind}`;
}

function fill(s: CaptureSettings, st?: StoredState): void {
  $<HTMLInputElement>('captureEnabled').checked = s.captureEnabled;
  $<HTMLInputElement>('showVideoButton').checked = s.showVideoButton;
  $<HTMLInputElement>('compactVideoButton').checked = s.videoButtonStyle === 'compact';
  $<HTMLSelectElement>('bypassKey').value = s.bypassKey;
  $<HTMLInputElement>('holdToCapture').checked = s.holdToCapture;
  $<HTMLTextAreaElement>('extensions').value = s.extensions.join(' ');
  $<HTMLTextAreaElement>('mimeTypes').value = s.mimeTypes.join('\n');
  $<HTMLInputElement>('minSize').value = String(Math.round(s.minSize / 1024));
  $<HTMLTextAreaElement>('excludedSites').value = s.excludedSites.join('\n');
  $<HTMLTextAreaElement>('videoSites').value = s.videoSites.join('\n');
  if (st) {
    $('source-line').textContent =
      st.settingsSource === 'app'
        ? t('localOverridesApp', st.appVersion ? ` (v${st.appVersion})` : '')
        : t('usingLocalSettings');
  }
}

function read(): Partial<CaptureSettings> {
  const lines = (id: string) => $<HTMLTextAreaElement>(id).value.split(/\n+/).map((s) => s.trim()).filter(Boolean);
  return {
    captureEnabled: $<HTMLInputElement>('captureEnabled').checked,
    showVideoButton: $<HTMLInputElement>('showVideoButton').checked,
    videoButtonStyle: $<HTMLInputElement>('compactVideoButton').checked ? 'compact' : 'full',
    bypassKey: $<HTMLSelectElement>('bypassKey').value as CaptureSettings['bypassKey'],
    holdToCapture: $<HTMLInputElement>('holdToCapture').checked,
    extensions: $<HTMLTextAreaElement>('extensions').value.split(/[\s,;]+/).filter(Boolean),
    mimeTypes: lines('mimeTypes'),
    minSize: Math.max(0, Number($<HTMLInputElement>('minSize').value) || 0) * 1024,
    excludedSites: lines('excludedSites'),
    videoSites: lines('videoSites'),
  };
}

async function load(): Promise<void> {
  const r = await api.storage.local.get(STATE_KEY);
  const st = normalizeState(r[STATE_KEY]);
  fill(st.settings, st);
}

form.addEventListener('submit', async (e) => {
  e.preventDefault();
  const r = await sendInternal<{ ok: boolean; state?: StoredState; error?: string }>({ kind: 'saveSettings', settings: read() });
  if (r?.ok && r.state) {
    fill(r.state.settings, r.state);
    setStatus(t('saved'), 'ok');
  } else setStatus(r?.error ?? t('couldNotSave'), 'bad');
});

$('reset').addEventListener('click', () => {
  fill(DEFAULT_SETTINGS);
  setStatus(t('defaultsRestored'));
});

$('sync').addEventListener('click', async () => {
  setStatus(t('askingPrism'));
  const r = await sendInternal<{ ok: boolean; state?: StoredState; error?: string }>({ kind: 'syncSettings' });
  if (r?.ok && r.state) {
    fill(r.state.settings, r.state);
    setStatus(t('settingsSynced'), 'ok');
  } else setStatus(t('syncFailed', r?.error ?? t('noAnswer')), 'bad');
});

// ---- "Let me move the video button" (#366): saved at once, apart from the form ---------------

const movable = $<HTMLInputElement>('movableButton');
const savedSites = $<HTMLElement>('saved-sites');
const sitesList = $<HTMLUListElement>('sites');
const removeBtn = $<HTMLButtonElement>('sites-remove');
let spots: SavedSpots = {};
/** Ticked sites; kept across re-renders so a change from a tab doesn't clear the choice. */
const selected = new Set<string>();

function renderSites(): void {
  const hosts = Object.keys(spots).sort();
  for (const h of [...selected]) if (!hosts.includes(h)) selected.delete(h);
  sitesList.replaceChildren(
    ...hosts.map((host) => {
      const li = document.createElement('li');
      li.className = 'site';
      const label = document.createElement('label');
      label.className = 'check';
      const input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = selected.has(host);
      input.addEventListener('change', () => {
        if (input.checked) selected.add(host);
        else selected.delete(host);
        removeBtn.disabled = selected.size === 0;
      });
      const name = document.createElement('span');
      name.className = 'host';
      name.textContent = host;
      name.title = host;
      label.append(input, name);
      li.append(label);
      return li;
    }),
  );
  savedSites.hidden = hosts.length === 0;
  removeBtn.disabled = selected.size === 0;
}

async function loadMovable(): Promise<void> {
  const r = await api.storage.local.get([MOVABLE_KEY, POSITIONS_KEY]);
  movable.checked = r[MOVABLE_KEY] === true;
  spots = normalizeSpots(r[POSITIONS_KEY]);
  renderSites();
}

movable.addEventListener('change', () => {
  void api.storage.local.set({ [MOVABLE_KEY]: movable.checked });
});

removeBtn.addEventListener('click', async () => {
  // Read again: the list on screen may be older than the stored one.
  const r = await api.storage.local.get(POSITIONS_KEY);
  spots = withoutSites(normalizeSpots(r[POSITIONS_KEY]), selected);
  selected.clear();
  await api.storage.local.set({ [POSITIONS_KEY]: spots });
  renderSites();
});

api.storage.onChanged.addListener((changes, area) => {
  if (area === 'local' && (changes[MOVABLE_KEY] || changes[POSITIONS_KEY])) void loadMovable();
});

// ---- Local Bridge (Snap/Flatpak Chromium) ---------------------------------------------------

const bridgeCard = $<HTMLElement>('bridge-card');
const bridgeHint = $<HTMLElement>('bridge-hint');
const bridgeCode = $<HTMLInputElement>('bridgeCode');
const bridgeConnect = $<HTMLButtonElement>('bridge-connect');
const bridgeDisconnect = $<HTMLButtonElement>('bridge-disconnect');
const bridgeStatus = $<HTMLElement>('bridge-status');

function setBridgeMsg(text: string, kind: '' | 'ok' | 'bad' = ''): void {
  bridgeStatus.textContent = text;
  bridgeStatus.className = `muted small ${kind}`;
}

async function loadBridge(): Promise<void> {
  if (IS_FIREFOX) {
    bridgeCard.hidden = true;
    return;
  }
  const info = await sendInternal<BridgeInfo>({ kind: 'bridgeStatus' });
  if (!info) return;
  const browserName = formatBrowserName(info.browser);
  const tr =
    info.connection.state === 'connected'
      ? info.connection.transport === 'bridge'
        ? ` · ${t('transportBridge')}`
        : ` · ${t('transportNative')}`
      : '';
  bridgeHint.textContent = t('bridgeSectionHint', `${browserName}${tr}`);
  bridgeDisconnect.hidden = !info.paired;
  if (info.paired && info.port) {
    setBridgeMsg(
      info.connection.state === 'connected' && info.connection.transport === 'bridge'
        ? `${t('bridgeConnected')} (127.0.0.1:${info.port})`
        : `127.0.0.1:${info.port}`,
      info.connection.state === 'connected' && info.connection.transport === 'bridge' ? 'ok' : '',
    );
  }
}

bridgeConnect.addEventListener('click', async () => {
  const code = bridgeCode.value.trim();
  if (!code) return;
  bridgeConnect.disabled = true;
  setBridgeMsg(t('askingPrism'));
  try {
    const r = await sendInternal<ActionResult>({ kind: 'saveBridge', code });
    if (r?.ok) {
      bridgeCode.value = '';
      setBridgeMsg(t('bridgeConnected'), 'ok');
      await loadBridge();
      await load();
    } else {
      setBridgeMsg(r?.error ?? t('somethingWentWrong'), 'bad');
    }
  } finally {
    bridgeConnect.disabled = false;
  }
});

bridgeDisconnect.addEventListener('click', async () => {
  bridgeDisconnect.disabled = true;
  try {
    await sendInternal<ActionResult>({ kind: 'clearBridge' });
    setBridgeMsg(t('bridgeDisconnected'));
    await loadBridge();
  } finally {
    bridgeDisconnect.disabled = false;
  }
});

onLanguageChange(() => {
  localizeDocument();
  void load();
  void loadBridge();
});

void initLanguage().then(async () => {
  localizeDocument();
  const detected = await detectWindowBrowser(IS_FIREFOX);
  if (detected) await sendInternal({ kind: 'reportBrowser', browser: detected });
  void loadMovable();
  void loadBridge();
  return load();
});
