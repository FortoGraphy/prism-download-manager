import { initLanguage, onLanguageChange, setDocumentLanguage, t } from '../shared/i18n';
import { api, sendInternal } from '../shared/api';
import { icons, prismMark } from '../shared/icons';
import { type MediaItem, type StreamFamily, groupStreams, humanSize, variantLabel } from '../shared/media';
import type { ActionResult, ConnectionInfo, PopupState } from '../shared/messages';
import type { BatchKind } from '../shared/protocol';

setDocumentLanguage();

const app = document.getElementById('app')!;
let tabId = -1;
let state: PopupState | null = null;
let busy = false;
/** The rendition picked in each stream's row (by family key); the best one otherwise. */
const chosen = new Map<string, string>();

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
  if (c.state === 'connected') return `<span class="chip ok" id="conn" data-state="connected"><span class="dot"></span>${t('connected')}${c.appVersion ? ` · v${esc(c.appVersion)}` : ''}</span>`;
  if (c.state === 'unknown') return `<span class="chip unknown" id="conn" data-state="unknown"><span class="dot"></span>${t('checking')}</span>`;
  return `<span class="chip bad" id="conn" data-state="${c.state}"><span class="dot"></span>${t('notConnected')}</span>`;
}

function alertCard(c: ConnectionInfo): string {
  if (c.state === 'connected' || c.state === 'unknown') return '';
  const missing = c.state === 'host_missing';
  const title = missing ? t('integrationMissing') : t('prismUnreachable');
  const hint = missing
    ? t('repairHint')
    : t('startOrRepairHint');
  return `<section class="alert glass" id="fix">
    <span class="ic">${icons.alert(18)}</span><b>${title}</b>
    <p>${hint}${c.error ? `<br><span class="small">${esc(t('details', c.error))}</span>` : ''}</p>
    <div class="actions">
      ${missing ? '' : `<button class="btn primary" data-act="launch">${icons.external(14)}${t('startPrism')}</button>`}
      <button class="btn" data-act="retry">${icons.refresh(14)}${t('retry')}</button>
    </div>
  </section>`;
}

function kindIcon(m: MediaItem): string {
  if (m.kind === 'audio') return icons.audio(16);
  if (m.kind === 'hls' || m.kind === 'dash') return icons.stream(16);
  return icons.film(16);
}

function mediaMeta(m: MediaItem, picker = false): string {
  const kind = m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || (m.kind === 'audio' ? t('audio') : t('video'));
  // With a quality picker next to it, the picker says the quality and size.
  return picker ? kind : [kind, m.live ? 'LIVE' : '', m.drm ? 'DRM' : '', m.quality, humanSize(m.size)].filter(Boolean).join(' · ');
}

function chosenOf(g: StreamFamily): MediaItem {
  return g.ordered.find((m) => m.key === chosen.get(g.key)) ?? g.primary;
}

/** One row per stream (#230); a stream seen in several qualities gets a picker. */
function mediaRow(g: StreamFamily): string {
  const m = chosenOf(g);
  const picker =
    g.ordered.length > 1
      ? `<select class="variant" data-fam="${esc(g.key)}" aria-label="${esc(t('quality'))}" title="${esc(t('quality'))}">${g.ordered
          .map((v) => `<option value="${esc(v.key)}"${v === m ? ' selected' : ''}>${esc([variantLabel(v), humanSize(v.size)].filter(Boolean).join(' · '))}</option>`)
          .join('')}</select>`
      : '';
  return `<div class="media" data-key="${esc(m.key)}">
    <span class="kind">${kindIcon(m)}</span>
    <span class="tx"><span class="name" title="${esc(m.url)}">${esc(m.name)}</span><span class="meta${picker ? ' has-variant' : ''}"><span>${esc(mediaMeta(m, !!picker))}</span>${picker}</span></span>
    <button class="btn" data-act="media" data-key="${esc(m.key)}">${icons.download(14)}${t('download')}</button>
  </div>`;
}

function subtitleRows(): string {
  const subs = state?.subtitles ?? [];
  if (!subs.length) return '';
  return `<h2>${t('subtitles')} <span class="count">${subs.length}</span></h2><div class="list">${subs
    .map((s, i) => {
      const label = [s.label || s.lang || s.ext.toUpperCase(), s.ext.toUpperCase()].filter(Boolean).join(' · ');
      return `<div class="media"><span class="kind">${icons.link(16)}</span><span class="tx"><span class="name" title="${esc(s.url)}">${esc(label)}</span></span><button class="btn" data-act="sub" data-idx="${i}">${icons.download(14)}${t('download')}</button></div>`;
    })
    .join('')}</div>`;
}

function mediaSection(media: MediaItem[]): string {
  const groups = groupStreams(media);
  return `<h2>${t('mediaOnPage')} <span class="count" id="media-count">${groups.length}</span>${
    groups.length ? `<span class="spacer"></span><button class="btn ghost small" data-act="clear" title="${esc(t('clearMediaHint'))}">${t('clearMedia')}</button>` : ''
  }</h2>
      <div class="list" id="media">${
        groups.length ? groups.map(mediaRow).join('') : `<div class="empty"><b>${t('noMedia')}</b>${t('playMediaHint')}</div>`
      }</div>${subtitleRows()}`;
}

function render(): void {
  if (!state) return;
  const { connection, media, state: st } = state;
  const capturing = st.settings.captureEnabled && !st.paused;
  app.innerHTML = `
    <header class="top">
      <span class="tile">${prismMark(24)}</span>
      <div class="brand"><b>Prism</b><span class="muted">${t('downloadManager')}</span></div>
      ${chip(connection)}
    </header>
    ${alertCard(connection)}
    <section class="row glass">
      <div class="tx"><b>${t('captureDownloads')}</b><span>${
        !st.settings.captureEnabled ? t('disabledInSettings') : st.paused ? t('capturePaused') : t('matchingOpenInPrism')
      }</span></div>
      <label class="switch" title="${t('pauseCapture')}"><input type="checkbox" id="capture" ${capturing ? 'checked' : ''} ${
        st.settings.captureEnabled ? '' : 'disabled'
      } aria-label="${t('captureDownloads')}"><span></span></label>
    </section>${(() => {
      const host = state.tabHost;
      if (!host) return '';
      const sitePaused = (st.pausedSites ?? []).includes(host);
      return `<section class="row glass">
        <div class="tx"><b>${esc(host)}</b><span>${esc(sitePaused ? t('sitePausedNotice') : t('pauseOnSiteHint'))}</span></div>
        <button class="btn small${sitePaused ? ' primary' : ''}" data-act="pause-site" data-host="${esc(host)}" data-paused="${sitePaused ? '0' : '1'}">${esc(sitePaused ? t('resumeOnSite') : t('pauseOnSite'))}</button>
      </section>`;
    })()}
    <section class="section glass" id="media-section">${mediaSection(media)}</section>
    <section class="grab">
      <button class="btn" data-act="collect" data-mode="links">${icons.link(18)}${t('allLinks')}</button>
      <button class="btn" data-act="collect" data-mode="images">${icons.image(18)}${t('allImages')}</button>
      <button class="btn" data-act="collect" data-mode="videos">${icons.film(18)}${t('allVideos')}</button>
    </section>
    <footer class="foot">
      <button class="btn ghost" data-act="open">${prismMark(16)}${t('openPrism')}</button>
      <span class="spacer"></span>
      <button class="btn ghost icon" data-act="options" title="${t('options')}" aria-label="${t('options')}">${icons.gear(16)}</button>
    </footer>`;
}

async function load(): Promise<void> {
  const s = await sendInternal<PopupState>({ kind: 'popupState', tabId });
  if (s) {
    state = s;
    render();
  }
}

/** Only the media list again: the rest of the popup (and what has focus there) stays. */
function renderMedia(): void {
  const section = document.getElementById('media-section');
  if (!state || !section) return render();
  section.innerHTML = mediaSection(state.media);
}

/** The page found more media, or moved on: the list follows (several arrivals, one refresh). */
let followTimer: ReturnType<typeof setTimeout> | undefined;
function follow(): void {
  clearTimeout(followTimer);
  followTimer = setTimeout(async () => {
    // Not while a quality list is open: it would close under the pointer.
    if (document.activeElement instanceof HTMLSelectElement) return follow();
    const s = await sendInternal<PopupState>({ kind: 'popupState', tabId });
    if (!s || !state) return;
    state.media = s.media;
    state.subtitles = s.subtitles;
    renderMedia();
  }, 700);
}

async function refreshStatus(): Promise<void> {
  const c = await sendInternal<ConnectionInfo>({ kind: 'refreshStatus' });
  if (c && state) {
    state.connection = c;
    render();
  }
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
        if (r?.ok) toast(t('sentToPrism'));
        break;
      case 'sub': {
        const sub = state?.subtitles?.[Number(el.dataset.idx)];
        if (sub) {
          r = await sendInternal<ActionResult>({ kind: 'downloadSubtitle', pageUrl: state?.tabUrl ?? '', title: state?.tabHost ?? 'subtitle', subtitle: sub });
          if (r?.ok) toast(t('sentToPrism'));
        }
        break;
      }
      case 'clear':
        r = await sendInternal<ActionResult>({ kind: 'clearMedia', tabId });
        if (r?.ok && state) {
          state.media = [];
          chosen.clear();
          renderMedia();
        }
        break;
      case 'collect':
        r = await sendInternal<ActionResult>({ kind: 'collect', tabId, mode: el.dataset.mode as BatchKind });
        if (r?.ok) toast(r.count === 1 ? t('sentOne') : r.count ? t('sentMany', String(r.count)) : t('nothingFound'));
        break;
      case 'open':
      case 'launch':
        r = await sendInternal<ActionResult>({ kind: 'openApp', page: 'main' });
        if (r?.ok) {
          if (a === 'open') window.close();
          else await refreshStatus();
        }
        break;
      case 'pause-site': {
        const host = el.dataset.host!;
        const nextPaused = el.dataset.paused === '1';
        r = await sendInternal<ActionResult>({ kind: 'pauseSite', host, paused: nextPaused });
        if (r?.ok) await load();
        break;
      }
      case 'retry':
        await refreshStatus();
        r = { ok: true };
        break;
    }
    if (r && !r.ok) toast(r.error ?? t('somethingWentWrong'), true);
    if (!r) toast(t('extensionRestarting'), true);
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
app.addEventListener('change', async (e) => {
  const t = e.target as HTMLInputElement;
  if (t instanceof HTMLSelectElement && t.dataset.fam) {
    chosen.set(t.dataset.fam, t.value);
    renderMedia();
    return;
  }
  if (t.id === 'capture') {
    await sendInternal({ kind: 'setPaused', paused: !t.checked });
    await load();
  }
});

api.runtime.onMessage.addListener((msg: { kind?: string; tabId?: number }) => {
  if (msg?.kind === 'mediaChanged' && msg.tabId === tabId) follow();
  return false;
});

onLanguageChange(() => {
  setDocumentLanguage();
  if (state) render();
});

(async () => {
  await initLanguage();
  setDocumentLanguage();
  const q = new URLSearchParams(location.search).get('tabId');
  if (q) tabId = Number(q);
  else {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    tabId = tab?.id ?? -1;
  }
  await load();
  await refreshStatus();
})();
