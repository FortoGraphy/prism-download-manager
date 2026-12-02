/**
 * Popup preview rendering: pure builders + a thin lazy-load layer.
 *
 * Contract the rest of the popup relies on:
 * - Builders return markup strings only (no DOM access), so they stay unit-testable. Stable selectors:
 *   `.media .name`, `[data-act="media"]` (unchanged legacy rows), plus `.pv-cell[data-key]`,
 *   `.imgs .tile[data-url]`, `[data-preview-off]`.
 * - Previews are **best effort**: every failure path ends in a kind glyph (`[data-fallback]`), never a
 *   broken image, spinner, or error toast. Nothing here ever proxies bytes through Prism.
 * - Loads are lazy: an `<img>` is created only when its tile scrolls into view, at most
 *   MAX_CONCURRENT_LOADS at a time; decoded size decides whether the tile survives
 *   (`keepDecodedImage`: avatars/tracking pixels drop out).
 * - Refresh safety: live playback lives in `playback.ts`. While `activePlaybackKey()` is set, callers
 *   must use `patchCell` / count patches instead of replacing markup wholesale.
 */
import { icons } from '../shared/icons';
import { type MediaItem, humanSize } from '../shared/media';
import { type ImageTile, keepDecodedImage } from '../shared/media-preview';
import { seekAttrs } from './playback-policy';

export const MAX_CONCURRENT_LOADS = 6;

export interface LoadRect {
  key: string;
  visible: boolean;
}

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

// ---- builders ---------------------------------------------------------------------

const MANIFEST_LABEL = 'Stream manifest · Download in Prism';

/** Video/manifest row cell: poster thumbnail (or glyph fallback) with a play affordance for progressive video. */
export function renderVideoCell(m: MediaItem, poster?: string): string {
  const manifest = m.kind === 'hls' || m.kind === 'dash';
  const inner = poster ? `<img class="pv-img" src="${esc(poster)}" alt="" loading="lazy" decoding="async" data-state="pending">` : `<span class="pv-glyph" data-fallback="1">${icons.film(20)}</span>`;
  const overlay = manifest
    ? `<span class="pv-tag">${MANIFEST_LABEL}</span><span class="pv-dl" title="Download in Prism">${icons.download(14)}</span>`
    : `<button class="btn pv-play" data-act="play" data-key="${esc(m.key)}" aria-label="Play preview" title="Play preview">${icons.play(14)}</button>`;
  const meta = [m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || m.kind, m.quality, humanSize(m.size)].filter(Boolean).join(' · ');
  return `<span class="pv-cell" data-key="${esc(m.key)}" data-kind="${esc(m.kind)}" data-src="${esc(m.url)}" title="${esc(meta || m.name)}">
        <span class="pv-body">${inner}</span>${overlay}
      </span>`;
}

/** Audio row controls: play button plus a seek slider that stays disabled until Range support is observed. */
export function renderAudioRowControls(ranged: boolean): string {
  const slider = seekAttrs(ranged);
  return `<span class="pv-audio">
        <button class="btn pv-play icon" data-act="play-audio" aria-label="Play preview" title="Play preview">${icons.play(12)}</button>
        <input class="pv-seek" type="range" min="0" max="0" step="1" value="0"${slider} aria-label="Seek in preview">
        <span class="pv-time">0:00</span>
      </span>`;
}

/** The images band under the media list. Empty input renders nothing at all. */
export function renderImagesBand(tiles: ImageTile[]): string {
  if (!tiles.length) return '';
  const cells = tiles
    .map(
      (t) =>
        `<button class="tile" data-act="tile" data-url="${esc(t.url)}" data-key="${esc(t.key)}" title="${esc(t.alt ?? t.name)}">
          <img alt="" loading="lazy" decoding="async" data-state="pending">
          <span class="dl">${icons.download(13)}</span>
          <span class="nm">${esc(t.name)}</span>
        </button>`,
    )
    .join('');
  return `<section class="imgs glass">
      <h2>Images on this page <span class="count" data-tile-count>${tiles.length}</span></h2>
      <div class="grid">${cells}</div>
    </section>`;
}

/** Refusal notice for excluded / account-lock sites — literal sentence, zero previews. */
export function renderPreviewOff(reason: string): string {
  return `<p class="pv-off" data-preview-off>${esc(reason)}</p>`;
}

// ---- lazy load queue ---------------------------------------------------------------

const settled = new Set<string>();
export function markLoaded(key: string): void {
  settled.add(key);
}
export function failKey(key: string): void {
  settled.add(key);
}
export function resetKeys(): void {
  settled.clear();
}

/** Keys to start now: visible, not already settled, in visibility order, bounded by free slots. */
export function computeLoadQueue(rects: LoadRect[], running = 0, maxConcurrent: number = MAX_CONCURRENT_LOADS): string[] {
  const slots = Math.max(0, maxConcurrent - running);
  if (!slots) return [];
  const out: string[] = [];
  for (const r of rects) {
    if (!r.visible || settled.has(r.key)) continue;
    out.push(r.key);
    if (out.length >= slots) break;
  }
  return out;
}

// ---- DOM glue ----------------------------------------------------------------------

/** Replace one cell container's children without touching anything else (used while a preview is live). */
export function patchCell(container: Element | null | undefined, html: string): void {
  if (!container) return;
  container.innerHTML = html;
}

function setState(el: HTMLImageElement | null, value: string): void {
  if (el) el.dataset.state = value;
}

/** Remove a culled/dead tile from the grid and keep the heading count honest. */
function dropTile(img: HTMLImageElement): void {
  const tile = img.closest<HTMLElement>('.tile');
  const band = img.closest<HTMLElement>('[data-imgs-band]') ?? document.querySelector('[data-imgs-band]');
  if (tile) tile.remove();
  const counter = band?.querySelector<HTMLElement>('[data-tile-count]');
  if (counter) counter.textContent = String(Math.max(0, Number(counter.textContent ?? 0) - 1));
}

/**
 * One request per tile (docs promise: "each asset is tried once"), gated on its decoded size before it
 * is shown. Avatars/tracking pixels are removed entirely so they can't be hovered or clicked, and a dead
 * URL leaves no hole. `url` comes from the tile's own data attribute; nothing here sends bytes through Prism.
 */
export function loadImageTile(img: HTMLImageElement, url: string, key: string, minPx?: number): void {
  let done = false;
  const settle = (state: string): void => {
    if (done) return;
    done = true;
    setState(img, state);
    if (state === 'failed' || state === 'tiny') {
      failKey(key);
      dropTile(img);
    } else markLoaded(key);
  };
  img.decoding = 'async';
  img.onload = () => {
    // Unsigned/undecodable sizes (0x0 before decode completes) stay in; tiny squares get culled.
    if (!keepDecodedImage(img.naturalWidth, img.naturalHeight, minPx)) {
      settle('tiny');
      return;
    }
    settle('ready');
  };
  img.onerror = () => settle('failed');
  img.src = url;
}

/**
 * Observe `.tile[data-url]` / `.pv-img[data-state=pending]` inside `root`, loading at most
 * MAX_CONCURRENT_LOADS images at a time as they enter the viewport. Returns a cleanup function.
 */
export function startPreviewLoading(root: HTMLElement, urlsByKey: Map<string, string>, minPx?: number): () => void {
  if (!('IntersectionObserver' in globalThis)) return () => {};
  const order: string[] = [];
  let running = 0;
  const io = new IntersectionObserver(
    (entries) => {
      for (const e of entries) {
        const host = (e.target as HTMLElement).closest<HTMLElement>('[data-key]') ?? (e.target as HTMLElement);
        const key = host.dataset.key;
        if (!key) continue;
        const at = order.indexOf(key);
        if (at >= 0) order.splice(at, 1);
        if (e.isIntersecting) order.push(key);
      }
      flush();
    },
    { rootMargin: '80px' },
  );

  const flush = (): void => {
    const rects: LoadRect[] = order.map((key) => ({ key, visible: true }));
    for (const key of computeLoadQueue(rects, running)) {
      const node = root.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
      if (!node) continue;
      const img = node.querySelector<HTMLImageElement>('img[data-state="pending"]');
      const url = urlsByKey.get(key);
      if (!img || !url) {
        if (img) setState(img, 'na');
        markLoaded(key);
        continue;
      }
      running++;
      loadImageTile(img, url, key, minPx);
      setTimeout(() => {
        running = Math.max(0, running - 1);
        flush();
      }, 600);
    }
  };

  for (const el of root.querySelectorAll<HTMLElement>('.tile, .pv-cell')) io.observe(el);
  flush();
  return () => io.disconnect();
}
