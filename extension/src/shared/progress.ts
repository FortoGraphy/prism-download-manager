/** Download progress rows for the popup: normalize app `status.items` and render them safely. */
import { t } from './i18n';
import { icons } from './icons';
import { humanDuration, humanSize, humanSpeed } from './media';
import type { ConnectionState } from './messages';
import type { ProgressItem } from './protocol';

/** One `status.items` row as the popup renders it; unknown status strings stay readable. */
export interface ProgressViewItem extends Omit<ProgressItem, 'status'> {
  status: string;
}

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

const finiteNumber = (v: unknown): v is number => typeof v === 'number' && Number.isFinite(v);
const nonEmpty = (v: unknown): string | null => (typeof v === 'string' && v ? v : null);

/**
 * Coerce an untrusted `status.items` value into renderable rows. Non-objects and rows without a
 * status are dropped; missing or mistyped values fall back to safe defaults. A new app status
 * string is kept (rendered escaped) instead of breaking the popup.
 */
export function normalizeProgressItems(raw: unknown): ProgressViewItem[] {
  if (!Array.isArray(raw)) return [];
  const out: ProgressViewItem[] = [];
  for (const value of raw) {
    if (!value || typeof value !== 'object') continue;
    const r = value as Record<string, unknown>;
    const status = typeof r.status === 'string' ? r.status.trim() : '';
    if (!status) continue;
    out.push({
      id: typeof r.id === 'string' ? r.id : '',
      fileName: typeof r.fileName === 'string' ? r.fileName : '',
      status,
      percent: finiteNumber(r.percent) ? Math.max(0, Math.min(100, r.percent)) : null,
      downloaded: finiteNumber(r.downloaded) && r.downloaded > 0 ? r.downloaded : 0,
      size: finiteNumber(r.size) && r.size > 0 ? r.size : null,
      speed: finiteNumber(r.speed) && r.speed > 0 ? r.speed : null,
      etaSeconds: finiteNumber(r.etaSeconds) && r.etaSeconds >= 0 ? r.etaSeconds : null,
      detail: nonEmpty(r.detail),
      queue: nonEmpty(r.queue),
      error: nonEmpty(r.error),
      finishedAt: finiteNumber(r.finishedAt) && r.finishedAt > 0 ? r.finishedAt : null,
    });
  }
  return out;
}

/** The Downloads slot only shows while connected and non-empty (stale rows stay hidden). */
export function shouldShowProgress(connection: ConnectionState | undefined, items: ProgressViewItem[] | null): boolean {
  return connection === 'connected' && !!items?.length;
}

/** Poll (or resume on visibility) only while visible, connected, and there is a list to follow. */
export function shouldPollProgress(connection: ConnectionState | undefined, items: ProgressViewItem[] | null, hidden: boolean): boolean {
  return !hidden && shouldShowProgress(connection, items);
}

function statusLabel(s: string): string {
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
    default:
      return s;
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

function progressRow(p: ProgressViewItem): string {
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
  // While connecting/loading (percent null) the bar stays empty; no guessed fill.
  const width = p.status === 'completed' ? 100 : p.percent == null ? 0 : Math.max(0, Math.min(100, p.percent));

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
    default:
      left = p.detail || '';
  }
  const name = p.fileName || t('download');
  return `<div class="media dl">
    <span class="kind ${tile}">${icon}</span>
    <span class="tx">
      <span class="line"><span class="name" title="${esc(name)}">${esc(name)}</span>${right}</span>
      <span class="bar ${bar}"><i style="width: ${width}%"></i></span>
      <span class="meta"><span class="left">${esc(left)}</span><span class="sz">${esc(rightMeta)}</span></span>
    </span>
  </div>`;
}

/** The Downloads section (at most three rows plus a "+N more" line). */
export function progressSectionHtml(items: ProgressViewItem[]): string {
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
