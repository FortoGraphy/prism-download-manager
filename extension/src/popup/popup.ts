import { initLanguage, onLanguageChange, setDocumentLanguage, t } from '../shared/i18n';
import { api, sendInternal } from '../shared/api';
import { icons, prismMark } from '../shared/icons';
import { type MediaItem, type StreamFamily, groupStreams, humanDuration, humanSize, humanSpeed, variantLabel } from '../shared/media';
import type { ActionResult, ConnectionInfo, PopupState, ProgressResult } from '../shared/messages';
import type { BatchKind, ProgressItem } from '../shared/protocol';

setDocumentLanguage();

const app = document.getElementById('app')!;
const PROGRESS_POLL_MS = 1000;
let tabId = -1;
let state: PopupState | null = null;
let busy = false;
/** The eventual list from the last progress poll; null = nothing shown / unsupported. */
let progress: ProgressItem[] | null = null;
let progressTimer: ReturnType<typeof setTimeout> | undefined;
let progressBusy = false;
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

/** Downloads in Prism (status reply `items`): rows reuse `.media`; values come from core `summary`. */
function statusLabel(s: ProgressItem['status']): string {
  switch (s) {
    case 'connecting':
      return t('progressConnecting');
    case 'downloading':
      return t('progressDownloading');
    case 'retrying':
      return t('progressRetrying');
    case 'paused':
      return t('progressPaused');
    case 'processing':
      return t('progressProcessing');
    case 'queued':
      return t('progressQueued');
    case 'completed':
      return t('progressCompleted');
    case 'failed':
      return t('progressFailed');
  }
}

function formatPct(pct: number | null): string {
  if (pct == null || !Number.isFinite(pct)) return '';
  if (pct >= 100) return '100%';
  return `${pct.toFixed(1)}%`;
}

function bytesPair(done: number, size: number | null): string {
  if (!size || size <= 0) return humanSize(done) || '';
  const d = humanSize(done, 2) || '0 B';
  const s = humanSize(size, 2);
  const [dn, du] = d.split(' ');
  const [, su] = s.split(' ');
  // Same unit: "1.36 / 3.12 GB" (like the mockup). Mixed units keep both and one decimal.
  return du && du === su ? `${dn} / ${s}` : `${d} / ${humanSize(size)}`;
}

function progressRow(p: ProgressItem): string {
  const active = p.status === 'connecting' || p.status === 'downloading' || p.status === 'retrying' || p.status === 'processing';
  let tile = 'active';
  let icon = icons.download(16);
  if (p.status === 'connecting') icon = icons.refresh(16);
  else if (p.status === 'retrying') {
    tile = 'paused';
    icon = icons.refresh(16);
  } else if (p.status === 'processing') icon = icons.refresh(16);
  else if (p.status === 'paused') {
    tile = 'paused';
    icon = icons.pause(16);
  } else if (p.status === 'queued') {
    tile = 'queued';
    icon = icons.file(16);
  } else if (p.status === 'completed') {
    tile = 'done';
    icon = icons.check(16);
  } else if (p.status === 'failed') {
    tile = 'failed';
    icon = icons.alert(16);
  }

  const pct = formatPct(p.percent);
  const showPct = (p.status === 'downloading' || p.status === 'processing') && pct !== '';
  const warn = p.status === 'paused' || p.status === 'retrying';
  const stateClass = p.status === 'completed' ? 'ok' : p.status === 'failed' ? 'bad' : warn ? 'warn' : '';
  const right = showPct ? `<b class="pct">${esc(pct)}</b>` : `<span class="state ${stateClass}">${esc(statusLabel(p.status))}</span>`;

  let bar = 'active';
  if (warn) bar = 'paused';
  else if (p.status === 'queued') bar = 'queued';
  else if (p.status === 'completed') bar = 'done';
  else if (p.status === 'failed') bar = 'failed';
  const indeterminate = active && p.percent == null;
  const width = p.status === 'completed' ? 100 : p.percent == null ? (active ? 35 : 0) : Math.max(0, Math.min(100, p.percent));

  const size = p.size && p.size > 0 ? p.size : null;
  let left = '';
  let rightMeta = '';
  switch (p.status) {
    case 'connecting':
      left = p.detail || t('progressConnecting');
      rightMeta = size ? humanSize(size) : '';
      break;
    case 'downloading': {
      const speed = humanSpeed(p.speed);
      const eta = humanDuration(p.etaSeconds);
      left = speed ? `${speed}${eta ? ` · ${t('progressTimeLeft', eta)}` : ''}` : t('progressDownloading');
      rightMeta = bytesPair(p.downloaded, size);
      break;
    }
    case 'retrying':
      left = p.detail || t('progressRetrying');
      break;
    case 'processing':
      left = p.detail || t('progressProcessing');
      rightMeta = bytesPair(p.downloaded, size);
      break;
    case 'paused':
      left = size ? bytesPair(p.downloaded, size) : t('progressPaused');
      break;
    case 'queued':
      left = p.queue ? t('progressWaitingIn', p.queue) : t('progressQueued');
      rightMeta = size ? humanSize(size) : '';
      break;
    case 'completed':
      left = t('progressFinished');
      rightMeta = humanSize(size ?? p.downloaded);
      break;
    case 'failed':
      left = p.error || t('progressFailed');
      break;
  }
  return `<div class="media dl">
    <span class="kind ${tile}">${icon}</span>
    <span class="tx">
      <span class="line"><span class="name" title="${esc(p.fileName)}">${esc(p.fileName)}</span>${right}</span>
      <span class="bar ${bar}${indeterminate ? ' indeterminate' : ''}"><i style="width: ${width}%"></i></span>
      <span class="meta"><span class="left">${esc(left)}</span><span class="sz">${esc(rightMeta)}</span></span>
    </span>
  </div>`;
}

function progressSection(items: ProgressItem[]): string {
  if (!items.length) return '';
  const shown = items.slice(0, 3);
  const more = items.length - shown.length;
  const speed = items.reduce((sum, p) => sum + (p.status === 'downloading' ? (p.speed ?? 0) : 0), 0);
  const rate = speed > 0 ? `<span class="spacer"></span><span class="rate">${esc(humanSpeed(speed))}</span>` : '';
  const moreLine = more > 0 ? `<div class="more">${esc(t('progressMore', String(more)))}</div>` : '';
  return `<section class="section glass" id="downloads" aria-label="${esc(t('downloads'))}">
    <h2>${esc(t('downloads'))} <span class="count">${items.length}</span>${rate}</h2>
    <div class="list">${shown.map(progressRow).join('')}${moreLine}</div>
  </section>`;
}

/** The slot between the alert card and the capture row; empty when unreachable/old app/empty. */
function progressSlotHtml(): string {
  if (!state || state.connection.state !== 'connected' || !progress?.length) return '';
  return progressSection(progress);
}

function renderProgress(): void {
  const slot = document.getElementById('progress-slot');
  if (slot) slot.innerHTML = progressSlotHtml();
}

function stopProgressPolling(): void {
  if (progressTimer) clearTimeout(progressTimer);
  progressTimer = undefined;
}

function scheduleProgressPolling(): void {
  stopProgressPolling();
  if (!progress?.length || !state || state.connection.state !== 'connected' || document.hidden) return;
  progressTimer = setTimeout(() => {
    progressTimer = undefined;
    void refreshProgress();
  }, PROGRESS_POLL_MS);
}

async function refreshProgress(): Promise<void> {
  if (progressBusy) return;
  progressBusy = true;
  try {
    const r = await sendInternal<ProgressResult>({ kind: 'progress' });
    if (!r || r.ok === false) {
      // Transport/app error: show the existing alert (or let `refreshStatus` report it) and stop.
      progress = null;
      stopProgressPolling();
      renderProgress();
      await refreshStatus();
      return;
    }
    if (!Array.isArray(r.items)) {
      // Old app: `status` has no progress items. Hide and stop; a future popup open checks again.
      progress = null;
      stopProgressPolling();
      renderProgress();
      return;
    }
    progress = r.items;
    renderProgress();
    scheduleProgressPolling();
  } finally {
    progressBusy = false;
  }
}

function mediaMeta(m: MediaItem, picker = false): string {
  const kind = m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || (m.kind === 'audio' ? t('audio') : t('video'));
  // With a quality picker next to it, the picker says the quality and size.
  return picker ? kind : [kind, m.quality, humanSize(m.size)].filter(Boolean).join(' · ');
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

function mediaSection(media: MediaItem[]): string {
  const groups = groupStreams(media);
  return `<h2>${t('mediaOnPage')} <span class="count" id="media-count">${groups.length}</span>${
    groups.length ? `<span class="spacer"></span><button class="btn ghost small" data-act="clear" title="${esc(t('clearMediaHint'))}">${t('clearMedia')}</button>` : ''
  }</h2>
      <div class="list" id="media">${
        groups.length ? groups.map(mediaRow).join('') : `<div class="empty"><b>${t('noMedia')}</b>${t('playMediaHint')}</div>`
      }</div>`;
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
    <div id="progress-slot">${progressSlotHtml()}</div>
    <section class="row glass">
      <div class="tx"><b>${t('captureDownloads')}</b><span>${
        !st.settings.captureEnabled ? t('disabledInSettings') : st.paused ? t('capturePaused') : t('matchingOpenInPrism')
      }</span></div>
      <label class="switch" title="${t('pauseCapture')}"><input type="checkbox" id="capture" ${capturing ? 'checked' : ''} ${
        st.settings.captureEnabled ? '' : 'disabled'
      } aria-label="${t('captureDownloads')}"><span></span></label>
    </section>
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
    renderMedia();
  }, 700);
}

async function refreshStatus(): Promise<void> {
  const c = await sendInternal<ConnectionInfo>({ kind: 'refreshStatus' });
  if (c && state) {
    state.connection = c;
    if (c.state !== 'connected') {
      progress = null;
      stopProgressPolling();
    }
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
        if (r?.ok) {
          toast(t('sentToPrism'));
          void refreshProgress();
        }
        break;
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
          else {
            await refreshStatus();
            void refreshProgress();
          }
        }
        break;
      case 'retry':
        await refreshStatus();
        void refreshProgress();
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
  await refreshProgress();
})();

window.addEventListener('pagehide', stopProgressPolling);
