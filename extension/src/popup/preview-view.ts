/**
 * Popup preview rendering: pure builders + a thin lazy-load layer.
 *
 * Contract the rest of the popup relies on:
 * - Builders return markup strings only (no DOM access), so they stay unit-testable. Stable selectors:
 *   `.media .name`, `[data-act="media"]` (unchanged legacy rows), plus `.pv-cell[data-key]`,
 *   `.imgs .tile[data-url]`, `[data-preview-off]`.
 * - Previews are **best effort**: every failure path ends in a kind glyph (`[data-fallback]`), never a
 *   broken image, spinner, or error toast. Nothing here ever proxies bytes through Prism.
 * - Loads are lazy and capped: images render **src-less**; the queue assigns `src` only when the tile/cell
 *   scrolls into view, at most MAX_CONCURRENT_LOADS requests across the whole popup at a time; decoded size
 *   decides survival (`keepDecodedImage`: avatars/tracking pixels are removed from the grid entirely).
 *   Claim state lives on the node (`img.dataset.req`) because the popup replaces markup on every refresh -
 *   key-based bookkeeping would mark brand-new nodes as already loaded and leave them invisible.
 * - Refresh safety: live playback lives in `playback.ts`. While `activePlaybackKey()` is set, callers
 *   must use `patchCell` / count patches instead of replacing markup wholesale.
 */
import { icons } from '../shared/icons';
import { type MediaItem, humanSize } from '../shared/media';
import { type ImageTile, keepDecodedImage } from '../shared/media-preview';
import { seekAttrs } from './playback-policy';

export const MAX_CONCURRENT_LOADS = 6;
/** Ceiling for a request that never answers, so one stalled CDN cannot occupy a load slot forever. */
export const LOAD_WATCHDOG_MS = 6000;
/** The concurrency budget of one preview surface. Owned by the caller so re-renders share it. */
export interface LoadSlots {
  running: number;
}

export interface LoadRect {
  key: string;
  visible: boolean;
  /** The node for this key already has a request in flight (or already settled). */
  claimed?: boolean;
}

function esc(s: string): string {
  return s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!);
}

// ---- failure surfaces --------------------------------------------------------------

export type TileState = 'ready' | 'tiny' | 'failed';
/** Where an image element lives when its request settles: a grid tile, a media row's cell, or nothing connected. */
export type SettleHost = 'tile' | 'cell' | 'gone';

/** Today's kind glyph, in the geometry the row already had: the one fallback every preview failure shows. */
export function glyphMarkup(kind: MediaItem['kind']): string {
  const icon = kind === 'audio' ? icons.audio(20) : kind === 'hls' || kind === 'dash' ? icons.stream(20) : icons.film(20);
  return `<span class="pv-glyph" data-fallback="1">${icon}</span>`;
}

/**
 * What settling means where the image lived: culled/dead **tiles** leave the grid (and the heading count),
 * dead/culled **posters** become their row's glyph inside the same cell, and a node a refresh replaced touches
 * nothing - the counter it would decrement belongs to a newer generation of markup.
 */
export function settleAction(host: SettleHost, state: TileState): 'drop' | 'glyph' | 'none' {
  if (state === 'ready' || host === 'gone') return 'none';
  return host === 'tile' ? 'drop' : 'glyph';
}

// ---- builders ---------------------------------------------------------------------

const MANIFEST_LABEL = 'Stream manifest · Download in Prism';

/** One rendition entry for the picker. `meta` is the secondary line (kind · bitrate, size). */
export interface QualityOption {
  key: string;
  label: string;
  meta?: string;
}

/**
 * The quality control: one chip naming the rendition in use, opening a menu of every address the site offered for
 * this stream. A video fetched many times (`v720.m3u8`, `post-640p.mp4`, the same file with a new signature) is ONE
 * row - each entry downloads exactly its own file, headers included. Empty for a lone stream: nothing to choose.
 * Pure builder: options arrive as plain data, so unit tests never need a DOM.
 */
export function renderQualityControl(famKey: string, options: QualityOption[], selectedKey: string): string {
  if (options.length < 2) return '';
  const chosen = options.find((o) => o.key === selectedKey) ?? options[0]!;
  const items = options
    .map(
      (o) =>
        `<button class="pv-qual-opt" role="menuitemradio" data-act="pick" data-key="${esc(o.key)}" data-fam="${esc(famKey)}" aria-checked="${o.key === chosen.key ? 'true' : 'false'}"${o.key === chosen.key ? ' data-current="1"' : ''}>${esc(o.label)}${o.meta ? `<em>${esc(o.meta)}</em>` : ''}</button>`,
    )
    .join('');
  return `<span class="pv-qual" data-open="0">
          <button class="pv-qual-btn" data-act="quality" data-fam="${esc(famKey)}" aria-haspopup="true" aria-expanded="false" title="Choose which copy to preview and download">${esc(chosen.label)}<i aria-hidden="true"></i></button>
          <span class="pv-qual-menu" role="menu" aria-label="Quality">${items}</span>
        </span>`;
}

/** Video/manifest row cell: poster thumbnail (or glyph fallback). Progressive strips are the control themselves — hover starts the silent loop, clicking turns sound on (Prism's own bar, never native player chrome); manifests are never playable. `top` is the quality picker, riding the strip's top-left corner. */
export function renderVideoCell(m: MediaItem, poster?: string, top = ''): string {
  const manifest = m.kind === 'hls' || m.kind === 'dash';
  const inner = poster ? `<img class="pv-img" data-src="${esc(poster)}" alt="" decoding="async" referrerpolicy="no-referrer" data-state="pending">` : `<span class="pv-glyph" data-fallback="1">${icons.film(20)}</span>`;
  // On a manifest the picker shares the head bar with its label; on a strip it sits alone at top-left and the
  // time keeps riding the bottom edge. No renditions → exactly the markup a lone stream always had.
  const overlay = manifest
    ? `${top ? `<span class="pv-top">${top}<span class="pv-tag">${MANIFEST_LABEL}</span></span>` : `<span class="pv-tag">${MANIFEST_LABEL}</span>`}<span class="pv-dl" title="Download in Prism">${icons.download(14)}</span>`
    : `${top ? `<span class="pv-top">${top}</span>` : ''}<span class="pv-time pv-vtime">0:00</span>`;
  const meta = [m.kind === 'hls' ? 'HLS' : m.kind === 'dash' ? 'DASH' : m.mime || m.kind, m.quality, humanSize(m.size)].filter(Boolean).join(' · ');
  return `<span class="pv-cell"${manifest ? '' : ' data-act="play"'} data-key="${esc(m.key)}" data-kind="${esc(m.kind)}" data-src="${esc(m.url)}" title="${esc(meta || m.name)}">
        <span class="pv-body">${inner}</span>${overlay}
      </span>`;
}

/**
 * Audio row controls: quality picker (when renditions exist), play/pause button, seek bar, time readout - in that
 * order, the bar riding beside the button. The button carries the row key: a click must resolve to exactly one
 * media item, and its face shows what the click will do (`playing` renders the pause glyph, because the row owns
 * playback). Seek is disabled until byte-range support was observed on that asset (`seekAttrs`).
 */
export function renderAudioRowControls(key: string, ranged: boolean, playing = false, top = ''): string {
  const slider = seekAttrs(ranged);
  const label = playing ? 'Pause preview' : 'Play preview';
  return `<span class="pv-audio" data-playing="${playing ? 1 : 0}">
        ${top}<button class="btn pv-play icon" data-act="play-audio" data-key="${esc(key)}" aria-label="${label}" title="${label}">${playing ? icons.pause(12) : icons.play(12)}</button>
        <input class="pv-seek" type="range" min="0" max="0" step="any" value="0" style="--fill:0" aria-label="Seek in preview"${slider}>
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
          <img alt="" decoding="async" data-src="${esc(t.url)}" referrerpolicy="no-referrer" data-state="pending">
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
//
// Nothing about load state is stored by media/tile key. The popup re-renders its whole body on every
// status refresh, so any key marked "done" here would make the *replacement* nodes - brand new `<img>`
// elements that never fetched anything - permanently invisible. The claim lives on the node itself
// (`img.dataset.req`) and `computeLoadQueue` only skips what it can see is already in flight.

/** Keys to start now: visible tiles whose node has no request yet, in visibility order, bounded by free slots. */
export function computeLoadQueue(rects: LoadRect[], running = 0, maxConcurrent: number = MAX_CONCURRENT_LOADS): string[] {
  const slots = Math.max(0, maxConcurrent - running);
  if (!slots) return [];
  const out: string[] = [];
  for (const r of rects) {
    if (!r.visible || r.claimed) continue;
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

/** Remove a culled/dead tile from *its own* band and keep that band's heading count honest. */
function dropTile(img: HTMLImageElement): void {
  const tile = img.closest<HTMLElement>('.tile');
  const counter = img.closest<HTMLElement>('[data-imgs-band]')?.querySelector<HTMLElement>('[data-tile-count]');
  tile?.remove();
  if (counter) counter.textContent = String(Math.max(0, Number(counter.textContent ?? 0) - 1));
}

/** A poster that died is replaced by its row's kind glyph, inside the same cell geometry. */
function fillCellGlyph(cell: HTMLElement): void {
  const body = cell.querySelector<HTMLElement>('.pv-body');
  if (body) body.innerHTML = glyphMarkup((cell.dataset.kind || 'video') as MediaItem['kind']);
}

export interface LoadHooks {
  minPx?: number;
  /** Reports the settled state per asset key, so the popup stops re-fetching what already failed. */
  onSettle?: (state: TileState, key: string) => void;
}

/**
 * One request per asset (docs promise: "each asset is tried once"), gated on decoded size before it is shown.
 * Avatars/tracking pixels leave the grid entirely so they can't be hovered or clicked; a dead poster becomes
 * its row's glyph; and a node the popup has already replaced settles silently without touching live DOM — that
 * is what keeps an old render generation from decrementing the current heading count. `url` comes from the
 * element's own data attribute; nothing here sends bytes through Prism.
 */
export function loadImageTile(img: HTMLImageElement, url: string, key: string, hooks: LoadHooks = {}): void {
  let done = false;
  const settle = (state: TileState): void => {
    if (done) return;
    done = true;
    setState(img, state);
    const host: SettleHost = !img.isConnected ? 'gone' : img.closest('.tile') ? 'tile' : img.closest('.pv-cell') ? 'cell' : 'gone';
    const action = settleAction(host, state);
    if (action === 'drop') dropTile(img);
    else if (action === 'glyph') {
      const cell = img.closest<HTMLElement>('.pv-cell');
      if (cell) fillCellGlyph(cell);
    }
    hooks.onSettle?.(state, key);
  };
  // Claim on the node: this is what keeps a re-render from being skipped as "already loaded".
  img.dataset.req = key;
  img.decoding = 'async';
  img.onload = () => {
    // Unsigned/undecodable sizes (0x0 before decode completes) stay in; tiny squares get culled.
    if (!keepDecodedImage(img.naturalWidth, img.naturalHeight, hooks.minPx)) {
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
 * MAX_CONCURRENT_LOADS images at a time as they enter the viewport. A slot is freed when its request settles;
 * the watchdog exists only so a request that never answers cannot occupy one forever. `onCull` reports assets
 * that ended tiny/failed, which the popup then stops offering.
 *
 * `slots` is the concurrency budget and it belongs to the **caller**: the popup re-renders constantly, and each
 * render starts a new observer. A per-loader counter would allow six loads per render generation, so the caller
 * passes one object for the whole document. Cleanup disconnects the observer and cancels outstanding watchdogs.
 */
export function startPreviewLoading(root: HTMLElement, urlsByKey: Map<string, string>, minPx?: number, onCull?: (key: string) => void, slots: LoadSlots = { running: 0 }): () => void {
  if (!('IntersectionObserver' in globalThis)) return () => {};
  const order: string[] = [];
  const timers = new Set<ReturnType<typeof setTimeout>>();
  let dead = false;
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
    if (dead) return;
    const rects: LoadRect[] = order.map((key) => {
      const node = root.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
      const img = node?.querySelector<HTMLImageElement>('img[data-src]');
      return { key, visible: !!node, claimed: !!img?.dataset.req };
    });
    for (const key of computeLoadQueue(rects, slots.running)) {
      const node = root.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"]`);
      if (!node) continue;
      const img = node.querySelector<HTMLImageElement>('img[data-src]');
      const url = urlsByKey.get(key);
      if (!img || !url) {
        if (img) setState(img, 'na');
        continue;
      }
      slots.running++;
      let released = false;
      let watchdog: ReturnType<typeof setTimeout> | undefined;
      const release = (): void => {
        if (released) return;
        released = true;
        if (watchdog !== undefined) {
          clearTimeout(watchdog);
          timers.delete(watchdog);
        }
        slots.running = Math.max(0, slots.running - 1);
        flush();
      };
      // Only a safety net: completion is what normally frees the slot, so "at most six at a time" holds even
      // for a CDN that keeps a connection open without answering.
      watchdog = setTimeout(release, LOAD_WATCHDOG_MS);
      timers.add(watchdog);
      loadImageTile(img, url, key, {
        minPx,
        onSettle: (state, settledKey) => {
          if (state !== 'ready') onCull?.(settledKey);
          release();
        },
      });
    }
  };

  for (const el of root.querySelectorAll<HTMLElement>('.tile, .pv-cell')) io.observe(el);
  flush();
  return () => {
    // Requests already in flight keep their own callback and free their slot when they settle — the budget is
    // shared, so the popup's next render generation sees them as still busy.
    dead = true;
    for (const t of timers) clearTimeout(t);
    timers.clear();
    io.disconnect();
  };
}
