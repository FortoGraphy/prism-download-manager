import { api, sendInternal } from '../shared/api';
import { icons, prismMark } from '../shared/icons';
import { type MediaItem, humanSize } from '../shared/media';
import type { ActionResult, ConnectionInfo, PopupState } from '../shared/messages';
import type { BatchKind } from '../shared/protocol';
import type { TabPreviews } from '../shared/preview-types';
import {
  renderAudioRowControls,
  renderImagesBand,
  renderPreviewOff,
  renderVideoCell,
  startPreviewLoading,
} from './preview-view';
import { endHoverPreview, playAudioPreview, playVideoPreview, stopActivePreview } from './preview-play';
import { activePlaybackKey, getMedia, mountCell, shutdownPlayback } from './playback';

const app = document.getElementById('app')!;
let tabId = -1;
let state: PopupState | null = null;
let previews: TabPreviews | null = null;
let busy = false;
let stopLoading: (() => void) | null = null;

const mediaByKey = (key: string): MediaItem | undefined => state?.media.find((m) => m.key === key);

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

function toast(text: string, bad = false): void {
  let t = document.querySelector<HTMLDivElement>('.toast');
  if (!t) {
    t = document.createElement('div');
    t.className = 'toast glass';
    t.setAttribute('role', 'status');
    document.body.append(t);
  }
  t.textContent = text;
  t.classList.toggle('bad', bad);
  t.classList.add('show');
  clearTimeout(Number(t.dataset.timer));
  t.dataset.timer = String(setTimeout(() => t!.classList.remove('show'), 2200));
}

function chip(c: ConnectionInfo): string {
  if (c.state === 'connected') return `<span class="chip ok" id="conn" data-state="connected"><span class="dot"></span>Connected${c.appVersion ? ` · v${esc(c.appVersion)}` : ''}</span>`;
  if (c.state === 'unknown') return `<span class="chip unknown" id="conn" data-state="unknown"><span class="dot"></span>Checking…</span>`;
  return `<span class="chip bad" id="conn" data-state="${c.state}"><span class="dot"></span>Not connected</span>`;
}

function alertCard(c: ConnectionInfo): string {
  if (c.state === 'connected' || c.state === 'unknown') return '';
  const missing = c.state === 'host_missing';
  const title = missing ? 'Browser integration isn’t installed' : 'Prism isn’t reachable';
  const hint = missing
    ? 'Fix: open Prism › Settings › Browser integration and click Repair.'
    : 'Start Prism, or open Prism › Settings › Browser integration › Repair. Downloads stay in the browser meanwhile.';
  return `<section class="alert glass" id="fix">
    <span class="ic">${icons.alert(18)}</span><b>${title}</b>
    <p>${hint}${c.error ? `<br><span class="small">Details: ${esc(c.error)}</span>` : ''}</p>
    <div class="actions">
      ${missing ? '' : `<button class="btn primary" data-act="launch">${icons.external(14)}Start Prism</button>`}
      <button class="btn" data-act="retry">${icons.refresh(14)}Retry</button>
    </div>
  </section>`;
}

function kindIcon(m: MediaItem): string {
  if (m.kind === 'audio') return icons.audio(16);
  if (m.kind === 'hls' || m.kind === 'dash') return icons.stream(16);
  return icons.film(16);
}

function mediaMeta(m: MediaItem): string {
  const kind = m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || m.kind;
  return [kind, m.quality, humanSize(m.size)].filter(Boolean).join(' · ');
}

/** Preview affordances for one row: video cell for videos, seek controls for audio, nothing for refusals. */
function previewFor(m: MediaItem): string {
  if (!previews || previews.offSite) return '';
  mountCell(m.key, m.kind);
  if (m.kind === 'audio') return renderAudioRowControls(!!previews.ranges[m.key]);
  if (m.kind === 'segment') return '';
  return renderVideoCell(m, previews.posters[m.key]);
}

function mediaRow(m: MediaItem): string {
  return `<div class="media" data-key="${esc(m.key)}">
    ${previewFor(m)}
    <span class="kind">${kindIcon(m)}</span>
    <span class="tx"><span class="name" title="${esc(m.url)}">${esc(m.name)}</span><span class="meta">${esc(mediaMeta(m))}</span></span>
    <button class="btn" data-act="media" data-key="${esc(m.key)}">${icons.download(14)}Download</button>
  </div>`;
}

function imagesHtml(): string {
  if (!previews) return '';
  if (previews.offSite) return renderPreviewOff(previews.offSite);
  if (state?.prefs?.showImages === false) return '';
  return renderImagesBand(previews.images);
}

function render(): void {
  if (!state) return;
  const { connection, media, state: st } = state;
  const capturing = st.settings.captureEnabled && !st.paused;
  app.innerHTML = `
    <header class="top">
      <span class="tile">${prismMark(24)}</span>
      <div class="brand"><b>Prism</b><span class="muted">Download manager</span></div>
      <span id="conn-slot">${chip(connection)}</span>
    </header>
    <div id="alert-slot">${alertCard(connection)}</div>
    <section class="row glass">
      <div class="tx"><b>Capture downloads</b><span>${
        !st.settings.captureEnabled ? 'Disabled in settings' : st.paused ? 'Paused — the browser downloads files itself' : 'Matching files open in Prism'
      }</span></div>
      <label class="switch" title="Pause capture"><input type="checkbox" id="capture" ${capturing ? 'checked' : ''} ${
        st.settings.captureEnabled ? '' : 'disabled'
      } aria-label="Capture downloads"><span></span></label>
    </section>
    <section class="section glass">
      <h2>Media on this page <span class="count" data-media-count>${media.length}</span></h2>
      <div class="list" data-media-list>${
        media.length
          ? media.map(mediaRow).join('')
          : `<div class="empty"><b>No media detected yet</b>Play a video or audio on the page and it will show up here.</div>`
      }</div>
      <div data-imgs-band>${imagesHtml()}</div>
    </section>
    <section class="grab">
      <button class="btn" data-act="collect" data-mode="links">${icons.link(18)}All links</button>
      <button class="btn" data-act="collect" data-mode="images">${icons.image(18)}All images</button>
      <button class="btn" data-act="collect" data-mode="videos">${icons.film(18)}All videos</button>
    </section>
    <footer class="foot">
      <button class="btn ghost" data-act="open">${prismMark(16)}Open Prism</button>
      <span class="spacer"></span>
      <button class="btn ghost icon" data-act="options" title="Options" aria-label="Options">${icons.gear(16)}</button>
    </footer>`;
  startLazyLoading();
}

/** Map of every preview URL we own (tiles + posters) for the lazy loader. */
function previewUrls(): Map<string, string> {
  const map = new Map<string, string>();
  if (!previews || previews.offSite) return map;
  if (state?.prefs?.showImages !== false) for (const t of previews.images) map.set(t.key, t.url);
  return map;
}

function startLazyLoading(): void {
  stopLoading?.();
  const urls = previewUrls();
  const band = document.querySelector<HTMLElement>('[data-imgs-band]');
  stopLoading = band ? startPreviewLoading(band, urls) : null;
  // Poster thumbnails live inside media rows: observe them from the list container too.
  const list = document.querySelector<HTMLElement>('[data-media-list]');
  if (list && previews && !previews.offSite) {
    const posters = new Map(Object.entries(previews.posters));
    const stop = startPreviewLoading(list, posters);
    const prev = stopLoading;
    stopLoading = () => {
      stop();
      prev?.();
    };
  }
}

/**
 * Refresh while a preview is playing must NOT replace the media list markup — that would destroy the live
 * element (and its registry handle in `playback.ts`). Only chips, counts, alert card, the row list *below*
 * the playing row, and the images band get patched. This rule lives here because it is the one thing
 * keeping `<video>`/`<audio>` alive across a status refresh.
 */
async function softRefresh(): Promise<void> {
  if (!state) return;
  const conn = document.getElementById('conn-slot');
  if (conn) conn.innerHTML = chip(state.connection);
  const alert = document.getElementById('alert-slot');
  if (alert) alert.innerHTML = alertCard(state.connection);
  const count = document.querySelector('[data-media-count]');
  if (count) count.textContent = String(state.media.length);
  // Rows that are not playing may be replaced; the active row keeps its node untouched.
  const list = document.querySelector<HTMLElement>('[data-media-list]');
  const active = activePlaybackKey();
  if (list && active) {
    const live = new Set(state.media.map((m) => m.key));
    for (const m of state.media) {
      if (m.key === active) continue;
      const row = list.querySelector<HTMLElement>(`.media[data-key="${CSS.escape(m.key)}"]`);
      const fresh = document.createElement('div');
      fresh.innerHTML = mediaRow(m);
      if (row) row.replaceWith(fresh.firstElementChild!);
      else list.append(fresh.firstElementChild!);
    }
    // Rows whose media disappeared (segments pruned when a manifest arrives): no stale Download buttons.
    for (const row of [...list.querySelectorAll<HTMLElement>('.media')]) {
      if (!live.has(row.dataset.key ?? '')) row.remove();
    }
  } else if (list) {
    list.innerHTML = state.media.map(mediaRow).join('') || `<div class="empty"><b>No media detected yet</b>Play a video or audio on the page and it will show up here.</div>`;
  }
  const band = document.querySelector('[data-imgs-band]');
  if (band) band.innerHTML = imagesHtml();
  startLazyLoading();
}

async function load(): Promise<void> {
  const s = await sendInternal<PopupState>({ kind: 'popupState', tabId });
  if (s) {
    state = s;
    render();
    const scan = await sendInternal<TabPreviews>({ kind: 'scanPreviews', tabId });
    // Assign whenever the background answers: a pure-audio page (no images, no posters) must still get its
    // play buttons and sliders, and a refusal must show even with an empty media list.
    if (scan) {
      previews = scan;
      render();
    }
  }
}

async function refreshStatus(): Promise<void> {
  const c = await sendInternal<ConnectionInfo>({ kind: 'refreshStatus' });
  if (!c || !state) return;
  state.connection = c;
  if (activePlaybackKey()) await softRefresh();
  else render();
}

async function act(el: HTMLElement): Promise<void> {
  if (busy) return;
  const a = el.dataset.act;
  if (a === 'options') {
    await api.runtime.openOptionsPage();
    return;
  }
  busy = true;
  (el as HTMLButtonElement).disabled = true;
  try {
    let r: ActionResult | undefined;
    switch (a) {
      case 'media':
        r = await sendInternal<ActionResult>({ kind: 'downloadMedia', tabId, key: el.dataset.key! });
        if (r?.ok) toast('Sent to Prism');
        break;
      case 'play': {
        const m = mediaByKey(el.dataset.key ?? '');
        if (m) {
          const live = getMedia(m.key);
          if (live && !live.paused && !live.muted) {
            stopActivePreview();
            live.pause();
            live.muted = true;
            live.controls = false;
          } else await playVideoPreview(tabId, m, { muted: false, ranged: !!previews?.ranges[m.key] });
        }
        r = { ok: true };
        break;
      }
      case 'play-audio': {
        const m = mediaByKey(el.dataset.key ?? '');
        if (m) await playAudioPreview(tabId, m);
        r = { ok: true };
        break;
      }
      case 'tile':
        r = await sendInternal<ActionResult>({ kind: 'downloadImage', tabId, url: el.dataset.url!, text: el.querySelector('.nm')?.textContent ?? undefined });
        if (r?.ok) toast('Sent to Prism');
        break;
      case 'collect':
        r = await sendInternal<ActionResult>({ kind: 'collect', tabId, mode: el.dataset.mode as BatchKind });
        if (r?.ok) toast(r.count ? `Sent ${r.count} item${r.count === 1 ? '' : 's'} to Prism` : 'Nothing found on this page');
        break;
      case 'open':
      case 'launch':
        r = await sendInternal<ActionResult>({ kind: 'openApp', page: 'main' });
        if (r?.ok) {
          if (a === 'open') window.close();
          else await refreshStatus();
        }
        break;
      case 'retry':
        await refreshStatus();
        r = { ok: true };
        break;
    }
    if (r && !r.ok) toast(r.error ?? 'Something went wrong', true);
    if (!r) toast('Prism extension is restarting — try again', true);
  } finally {
    busy = false;
    (el as HTMLButtonElement).disabled = false;
    if (a !== 'retry' && a !== 'launch') void refreshStatus();
  }
}

app.addEventListener('click', (e) => {
  const el = (e.target as HTMLElement).closest<HTMLElement>('[data-act]');
  if (el) void act(el);
});
// Hover a progressive-video cell → muted looping preview; leaving it stops that preview only.
app.addEventListener('pointerover', (e) => {
  const cell = (e.target as HTMLElement).closest<HTMLElement>('.pv-cell[data-key]');
  if (!cell) return;
  const m = mediaByKey(cell.dataset.key ?? '');
  if (!m || m.kind !== 'video' || m.streamKind !== 'direct') return;
  const live = getMedia(m.key);
  if (live && !live.paused && !live.muted) return; // a clicked preview outranks the hover loop
  void playVideoPreview(tabId, m, { muted: true, ranged: !!previews?.ranges[m.key] });
});
app.addEventListener('pointerout', (e) => {
  const cell = (e.target as HTMLElement).closest<HTMLElement>('.pv-cell[data-key]');
  if (!cell) return;
  const to = e.relatedTarget as HTMLElement | null;
  if (to && cell.contains(to)) return;
  endHoverPreview(cell.dataset.key ?? '');
});
app.addEventListener('change', async (e) => {
  const t = e.target as HTMLInputElement;
  if (t.id === 'capture') {
    await sendInternal({ kind: 'setPaused', paused: !t.checked });
    await load();
  }
});
/**
 * Closing the popup ends previews: pause what we own and ask the background to drop header rules.
 * Async messages sent during unload can be dropped by the browser, so both `visibilitychange` (hidden —
 * the reliable one) and `pagehide` fire, and the worker-start sweep (`clearStalePreviewHeaders`) is the
 * backstop for anything that never arrived.
 */
function teardownPreviews(): void {
  void shutdownPlayback(async () => sendInternal({ kind: 'previewsGone' }));
}
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'hidden') teardownPreviews();
});
window.addEventListener('pagehide', teardownPreviews);

(async () => {
  const q = new URLSearchParams(location.search).get('tabId');
  if (q) tabId = Number(q);
  else {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    tabId = tab?.id ?? -1;
  }
  await load();
  await refreshStatus();
})();
