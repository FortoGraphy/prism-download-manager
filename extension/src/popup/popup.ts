import { api, sendInternal } from '../shared/api';
import { icons, prismMark } from '../shared/icons';
import { type MediaItem, type StreamFamily, familyOfMember, groupStreams, humanSize, variantLabel } from '../shared/media';
import type { ActionResult, ConnectionInfo, PopupState } from '../shared/messages';
import type { BatchKind } from '../shared/protocol';
import type { TabPreviews } from '../shared/preview-types';
import {
  renderAudioRowControls,
  renderImagesBand,
  renderPreviewOff,
  renderQualityControl,
  renderVideoCell,
  startPreviewLoading,
  type LoadSlots,
  type QualityOption,
} from './preview-view';
import { endHoverPreview, playAudioPreview, playVideoPreview, returnToSilentLoop } from './preview-play';
import { activePlaybackKey, forgetCell, getMedia, mountCell, setActivePlaybackKey, shutdownPlayback } from './playback';

const app = document.getElementById('app')!;
let tabId = -1;
let state: PopupState | null = null;
let previews: TabPreviews | null = null;
let busy = false;
let stopLoading: (() => void) | null = null;
// Assets this popup already saw fail or get culled. The renderer keeps offering their rows/tiles, so without
// this the queue would re-fetch them on every status refresh — the docs promise "each asset is tried once".
const droppedAssets = new Set<string>();
// One concurrency budget for the whole document: every render creates a new IntersectionObserver, and a
// per-loader counter would allow MAX_CONCURRENT_LOADS *per render generation*.
const previewSlots: LoadSlots = { running: 0 };
let stopPolling: (() => void) | null = null;
let stopMediaWatch: (() => void) | null = null;
/** How often an open popup asks whether its tab changed view - single-page apps navigate without events here. */
const ROUTE_POLL_MS = 2500;
/** Arrivals coalesce into one re-read: a feed loading twelve videos in a burst costs one popup refresh. */
const MEDIA_PUSH_MS = 700;
// Which rendition of each stream this popup is showing. Popup-side by design: the tab's list stays exactly what
// was sniffed (every address downloadable), and the default is always the best-known rendition.
const chosenByFamily = new Map<string, string>();
// Members rendered under each family key at last paint, so releasing a vanished row frees every asset it offered.
let renderedMembers = new Map<string, string[]>();

const displayGroups = (): StreamFamily[] => groupStreams((state?.media ?? []).filter((m) => m.kind !== 'segment'));

function chosenOf(g: StreamFamily): MediaItem {
  const key = chosenByFamily.get(g.key);
  // A stale choice (that rendition left the tab) falls back to the best-known copy rather than an empty row.
  return g.members.find((m) => m.key === key) ?? g.primary;
}

function qualityOptions(g: StreamFamily): QualityOption[] {
  return g.ordered.map((m) => ({
    key: m.key,
    label: variantLabel(m),
    meta: [m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || m.kind, humanSize(m.size)].filter(Boolean).join(' · '),
  }));
}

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
function previewFor(g: StreamFamily, m: MediaItem): string {
  if (!previews || previews.offSite) return '';
  mountCell(m.key, m.kind);
  const top = renderQualityControl(g.key, qualityOptions(g), m.key);
  if (m.kind === 'audio') return renderAudioRowControls(m.key, !!previews.ranges[m.key], activePlaybackKey() === m.key, top);
  if (m.kind === 'segment') return '';
  const poster = previews.posters[m.key];
  // A dead/culled poster stays a glyph: it must not be fetched again, and its row keeps its geometry.
  return renderVideoCell(m, poster && !droppedAssets.has(m.key) ? poster : undefined, top);
}

/** One row per stream. The row key is the rendition currently chosen; `data-fam` is what survives refreshes. */
function mediaRow(g: StreamFamily): string {
  const m = chosenOf(g);
  return `<div class="media" data-key="${esc(m.key)}" data-fam="${esc(g.key)}">
    ${previewFor(g, m)}
    <span class="kind">${kindIcon(m)}</span>
    <span class="tx"><span class="name" title="${esc(m.url)}">${esc(m.name)}</span><span class="meta">${esc(mediaMeta(m))}</span></span>
    <button class="btn" data-act="media" data-key="${esc(m.key)}">${icons.download(14)}Download</button>
  </div>`;
}

function imagesHtml(): string {
  if (!previews) return '';
  if (previews.offSite) return renderPreviewOff(previews.offSite);
  if (state?.prefs?.showImages === false) return '';
  return renderImagesBand(previews.images.filter((t) => !droppedAssets.has(t.key)));
}

function render(): void {
  if (!state) return;
  const { connection, state: st } = state;
  const groups = displayGroups();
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
      <h2>Media on this page <span class="count" data-media-count>${groups.length}</span></h2>
      <div class="list" data-media-list>${
        groups.length
          ? groups.map(mediaRow).join('')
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
  renderedMembers = new Map(groups.map((g) => [g.key, g.members.map((m) => m.key)]));
  startLazyLoading();
}

/** Every preview URL we own (tiles + posters), keyed by the element's `data-key`. One queue serves all of them. */
function previewUrls(): Map<string, string> {
  const map = new Map<string, string>();
  if (!previews || previews.offSite) return map;
  if (state?.prefs?.showImages !== false) for (const t of previews.images) if (!droppedAssets.has(t.key)) map.set(t.key, t.url);
  // Only the copy a row actually shows needs its poster: renditions the picker is not displaying stay unrequested,
  // so a six-rendition stream spends one tile's worth of the budget, not six.
  const shown = new Set([...renderedMembers.values()].flat());
  for (const [key, url] of Object.entries(previews.posters)) if (!droppedAssets.has(key) && shown.has(key)) map.set(key, url);
  return map;
}

/**
 * One lazy loader owns every preview image against one shared budget (`previewSlots`), so MAX_CONCURRENT_LOADS
 * bounds the whole document - not each render generation. Requests from a replaced render keep counting until
 * they settle, which is what stops a status refresh from starting duplicate loads.
 */
function startLazyLoading(): void {
  stopLoading?.();
  stopLoading = null;
  const urls = previewUrls();
  if (!urls.size) return;
  stopLoading = startPreviewLoading(app, urls, undefined, (key) => void droppedAssets.add(key), previewSlots);
}

/**
 * Refresh while a preview is playing must NOT replace the media list markup — that would destroy the live
 * element (and its registry handle in `playback.ts`). Only chips, counts, alert card, the rows around the
 * playing one, and the images band get patched. Row identity follows `data-fam`: a stream keeps its row across
 * refreshes even when the site hands over a better rendition mid-play, so playback never gets orphaned by
 * regrouping. This rule lives here because it is the one thing keeping `<video>`/`<audio>` alive across a status
 * refresh.
 */
async function softRefresh(): Promise<void> {
  if (!state) return;
  const conn = document.getElementById('conn-slot');
  if (conn) conn.innerHTML = chip(state.connection);
  const alert = document.getElementById('alert-slot');
  if (alert) alert.innerHTML = alertCard(state.connection);
  const groups = displayGroups();
  const count = document.querySelector('[data-media-count]');
  if (count) count.textContent = String(groups.length);
  const list = document.querySelector<HTMLElement>('[data-media-list]');
  const active = activePlaybackKey();
  const activeFam = active ? familyOfMember(groups, active)?.key : undefined;
  if (list && activeFam) {
    // Every stream gets exactly one card. Reuse whatever node already carries this family key - including the
    // inactive ones - because appending a fresh copy next to the old one is how duplicate rows multiplied under
    // playback: the removal pass only drops streams that vanished, so same-key copies survived every refresh.
    const pool = new Map<string, HTMLElement[]>();
    for (const n of [...list.querySelectorAll<HTMLElement>('.media')]) {
      const fam = n.dataset.fam ?? '';
      const bucket = pool.get(fam);
      if (bucket) bucket.push(n);
      else pool.set(fam, [n]);
    }
    const wanted: HTMLElement[] = [];
    for (const g of groups) {
      const bucket = pool.get(g.key) ?? [];
      let node = bucket.shift();
      if (!node) {
        const fresh = document.createElement('div');
        fresh.innerHTML = mediaRow(g);
        node = fresh.firstElementChild as HTMLElement;
      } else if (g.key !== activeFam) {
        // Inactive cards may be repainted in place (labels, quality chip, Download target): they own no playing
        // element, and the live class belongs to preview-play.ts, which looks rows up by data-key.
        const fresh = document.createElement('div');
        fresh.innerHTML = mediaRow(g);
        const src = fresh.firstElementChild as HTMLElement;
        node.className = 'media';
        node.dataset.key = src.dataset.key ?? '';
        node.dataset.fam = src.dataset.fam ?? '';
        node.innerHTML = src.innerHTML;
      }
      // Collapse any copies a previous build stacked under this key while we are here.
      for (const extra of bucket) extra.remove();
      wanted.push(node!);
    }
    const live = new Set(groups.map((g) => g.key));
    for (const row of [...list.querySelectorAll<HTMLElement>('.media')]) {
      const fam = row.dataset.fam ?? '';
      if (!live.has(fam)) {
        row.remove();
        for (const key of renderedMembers.get(fam) ?? []) forgetCell(key);
      }
    }
    // Appending moves existing nodes, which re-orders without ever destroying the playing element.
    for (const node of wanted) list.append(node);
  } else if (list) {
    list.innerHTML = groups.map(mediaRow).join('') || `<div class="empty"><b>No media detected yet</b>Play a video or audio on the page and it will show up here.</div>`;
  }
  renderedMembers = new Map(groups.map((g) => [g.key, g.members.map((m) => m.key)]));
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

/**
 * Re-read the tab without destroying live playback. Media lists belong to a page, and single-page apps move to
 * another view with no navigation event reaching this window — so the popup asks on its own, and the previous
 * view's rows (and their playing previews) go away instead of lingering until the next user action.
 */
async function reloadFromTab(): Promise<void> {
  const s = await sendInternal<PopupState>({ kind: 'popupState', tabId });
  if (!s) return;
  state = s;
  const scan = await sendInternal<TabPreviews>({ kind: 'scanPreviews', tabId });
  if (scan) previews = scan;
  // The active row keeps its node; rows whose media vanished are removed by softRefresh, which also releases
  // their registry entries, so nothing from the previous view keeps playing.
  if (activePlaybackKey()) await softRefresh();
  else render();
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
          // One strip, two modes: click for sound, click again straight back to the silent loop - both paths
          // keep playback running, because a paused "silent mode" is what looked broken in practice.
          if (live && !live.paused && !live.muted) await returnToSilentLoop(tabId, m);
          else await playVideoPreview(tabId, m, { muted: false, ranged: !!previews?.ranges[m.key] });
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
      case 'pick': {
        // Choosing a rendition switches what this row previews and downloads. Anything playing from that stream
        // ends cleanly first: the old address is not what the user picked any more.
        const fam = el.dataset.fam ?? '';
        const key = el.dataset.key ?? '';
        const active = activePlaybackKey();
        if (fam && key) {
          chosenByFamily.set(fam, key);
          if (active && familyOfMember(displayGroups(), active)?.key === fam) {
            getMedia(active)?.pause();
            forgetCell(active);
            setActivePlaybackKey(null);
          }
          // Same rule as every status refresh: never innerHTML over a live element.
          if (activePlaybackKey()) await softRefresh();
          else render();
          r = { ok: true };
        } else {
          r = { ok: false, error: 'That quality is no longer on the page' };
        }
        break;
      }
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
  // A quality menu closes on the next click anywhere - on the chip again, on the strip, outside the card.
  for (const open of [...document.querySelectorAll<HTMLElement>('.pv-qual[data-open="1"]')]) {
    if (el && open.contains(el)) continue;
    open.dataset.open = '0';
    open.querySelector<HTMLElement>('button[data-act="quality"]')?.setAttribute('aria-expanded', 'false');
  }
  if (!el) return;
  if (el.dataset.act === 'quality') {
    const wrap = el.closest<HTMLElement>('.pv-qual');
    if (wrap) {
      const opened = wrap.dataset.open !== '1';
      wrap.dataset.open = opened ? '1' : '0';
      el.setAttribute('aria-expanded', opened ? 'true' : 'false');
    }
    return;
  }
  void act(el);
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
 * Closing the popup ends previews: pause what we own, stop watching the tab, and ask the background to drop
 * header rules. Async messages sent during unload can be dropped by the browser, so both `visibilitychange`
 * (hidden — the reliable one) and `pagehide` fire, and the worker-start sweep (`clearStalePreviewHeaders`) is
 * the backstop for anything that never arrived.
 */
function teardownPreviews(): void {
  stopPolling?.();
  stopPolling = null;
  stopMediaWatch?.();
  stopMediaWatch = null;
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
  // A popup window can't be told when an SPA changes view, so it asks politely: one cheap `tabs.get` per tick,
  // and a re-read of previews only when the address actually moved. Sites that load normally are unaffected.
  let knownUrl: string | undefined;
  let routeCheckRunning = false;
  const pollRoute = async (): Promise<void> => {
    // Overlapping ticks are normal (a slow status reply outlasts the interval), so only one check runs at a time.
    if (routeCheckRunning || busy || document.visibilityState !== 'visible') return;
    routeCheckRunning = true;
    try {
      let url: string | undefined;
      try {
        url = (await api.tabs.get(tabId)).url;
      } catch {
        return; // tab closed: show what we have until the window closes
      }
      if (knownUrl === undefined) {
        knownUrl = url;
        return;
      }
      if (url !== knownUrl) {
        knownUrl = url;
        await reloadFromTab();
      }
    } finally {
      routeCheckRunning = false;
    }
  };
  void pollRoute();
  const timer = setInterval(() => void pollRoute(), ROUTE_POLL_MS);
  stopPolling = () => clearInterval(timer);

  // The background tells us when this tab's media list changes (a stream arrives from scrolling, a navigation
  // clears the list), so the list tracks the page instead of freezing at whatever was sniffed when we opened.
  // A feed firing off a dozen responses is one refresh, not twelve: arrivals coalesce into a single read.
  let pushTimer: ReturnType<typeof setTimeout> | null = null;
  const queueMediaRefresh = (): void => {
    if (pushTimer !== null) return;
    pushTimer = setTimeout(() => {
      pushTimer = null;
      if (document.visibilityState !== 'visible') return;
      // An action owns the popup while it runs (its own reply already refreshes), so wait for it to finish.
      if (busy) queueMediaRefresh();
      else void reloadFromTab();
    }, MEDIA_PUSH_MS);
  };
  api.runtime.onMessage.addListener((msg: unknown) => {
    const m = msg as { kind?: string; tabId?: number };
    if (m && typeof m === 'object' && m.kind === 'mediaChanged' && m.tabId === tabId) queueMediaRefresh();
  });
  stopMediaWatch = () => {
    if (pushTimer !== null) clearTimeout(pushTimer);
    pushTimer = null;
  };
})();
