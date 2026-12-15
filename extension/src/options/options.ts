import { localizeDocument, t } from '../shared/i18n';
import { api, sendInternal } from '../shared/api';
import { POSITIONS_KEY, type SavedPositions, normalizePositions, withoutSites } from '../shared/button-position';
import { prismMark } from '../shared/icons';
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

// ---- saved button positions -------------------------------------------------------

const sitesList = $<HTMLUListElement>('sites');
const sitesEmpty = $<HTMLParagraphElement>('sites-empty');
const removeBtn = $<HTMLButtonElement>('sites-remove');
let positions: SavedPositions = {};
/** Ticked sites; kept across re-renders so another tab's change doesn't clear the choice. */
const selected = new Set<string>();

function renderSites(): void {
  const hosts = Object.keys(positions).sort();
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
      const box = document.createElement('span');
      box.className = 'box';
      const name = document.createElement('span');
      name.className = 'host';
      name.textContent = host;
      name.title = host;
      label.append(input, box, name);
      li.append(label);
      // A stored position that is ignored because "Remember position" was switched off for the site.
      if (!positions[host]!.remember) {
        const tag = document.createElement('span');
        tag.className = 'tag';
        tag.textContent = t('positionOff');
        li.append(tag);
      }
      return li;
    }),
  );
  sitesEmpty.hidden = hosts.length > 0;
  removeBtn.disabled = selected.size === 0;
}

async function loadSites(): Promise<void> {
  const r = await api.storage.local.get(POSITIONS_KEY);
  positions = normalizePositions(r[POSITIONS_KEY]);
  renderSites();
}

removeBtn.addEventListener('click', async () => {
  // Read again: the list on screen may be older than the stored one.
  const r = await api.storage.local.get(POSITIONS_KEY);
  positions = withoutSites(normalizePositions(r[POSITIONS_KEY]), selected);
  selected.clear();
  await api.storage.local.set({ [POSITIONS_KEY]: positions });
  renderSites();
});

api.storage.onChanged.addListener((changes, area) => {
  if (area === 'local' && changes[POSITIONS_KEY]) void loadSites();
});

void load();
void loadSites();
