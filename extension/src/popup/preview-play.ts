/**
 * Thin playback engine for popup previews. All decisions come from `playback-policy.ts`; all node
 * identity lives in `playback.ts`. Everything here is best effort: any failure ends with the plain kind
 * glyph and a stop — never a retry loop, never a blocked list, never a blocked popup control.
 *
 * Nothing here sends bytes through Prism and nothing here probes servers: byte-range knowledge comes
 * from sniffed responses (`probeRange` is a lookup of recorded observations), and the Referer replay
 * rule for a row is created only when that row's preview starts.
 */
import { sendInternal } from '../shared/api';
import { icons } from '../shared/icons';
import type { MediaItem } from '../shared/media';
import { activePlaybackKey, getMedia, setActivePlaybackKey, storeMedia } from './playback';
import { applyPlayback, canSeek, hoverPlayable } from './playback-policy';
import { glyphMarkup } from './preview-view';

const mmss = (t: number): string => {
  if (!isFinite(t) || t < 0) return '0:00';
  const s = Math.floor(t % 60);
  return `${Math.floor(t / 60)}:${String(s).padStart(2, '0')}`;
};

const rowOf = (key: string): HTMLElement | null => document.querySelector<HTMLElement>(`.media[data-key="${CSS.escape(key)}"]`);
const cellBodyOf = (row: HTMLElement): HTMLElement | null => row.querySelector<HTMLElement>('.pv-body');
const timeOf = (row: HTMLElement): HTMLElement | null => row.querySelector<HTMLElement>('.pv-time');

/** Paint the played portion of a seek bar (`--fill` drives the track gradient in popup.css). */
function paintSeek(slider: HTMLInputElement, current: number, duration: number): void {
  const pct = duration > 0 ? Math.min(100, (current / duration) * 100) : 0;
  slider.style.setProperty('--fill', pct.toFixed(2));
}

/** A row whose media stopped working: kind glyph inside the same geometry, marked as a fallback. */
export function showGlyphFallback(row: HTMLElement, m: MediaItem): void {
  const body = cellBodyOf(row);
  if (body) body.innerHTML = glyphMarkup(m.kind);
}

function stopNode(key: string): void {
  const el = getMedia(key);
  if (!el) return;
  try {
    el.pause();
  } catch {
    /* already detached */
  }
}

/** Apply one policy event and run its effects against live nodes. */
function transition(event: Parameters<typeof applyPlayback>[1]): string | null {
  const res = applyPlayback({ active: activePlaybackKey() }, event);
  for (const e of res.effects) {
    // A row the policy stopped must stop looking live: it stays in the DOM, only its preview ends.
    rowOf(e.key)?.classList.remove('live');
    stopNode(e.key);
  }
  setActivePlaybackKey(res.state.active);
  return res.state.active;
}

/**
 * One failure is enough (signed/expiring/404 assets): swap in the glyph and stop. `stalled` only counts
 * when nothing has ever decoded — progressive streams stall routinely while buffering.
 */
function wireCommon(el: HTMLMediaElement, key: string, m: MediaItem, onFail: () => void): void {
  el.dataset.key = key;
  el.preload = 'metadata';
  const fail = (): void => {
    const row = rowOf(key);
    if (row) showGlyphFallback(row, m);
    onFail();
  };
  el.addEventListener('error', fail);
  el.addEventListener('stalled', () => {
    if (el.readyState === 0 && !el.currentTime) fail();
  });
}

/**
 * Replay this row's recorded Referer/Origin only while its preview can use it, **awaited**.
 * Assigning `src` fires the metadata GET synchronously; the rule reaches declarativeNetRequest only after a
 * message round trip through the worker. On a referer-gating CDN that race loses the very first request
 * (403 → `error` → the row falls back to a glyph for the whole session) — and referer-gating streams are the
 * exact reason this code exists. `sendInternal` never resolves-rejected, so at worst a click pays ~1 ms extra.
 */
function armStreamRule(tabId: number, m: MediaItem): Promise<void> {
  if (!m.headers?.Referer && !m.headers?.referer) return Promise.resolve();
  return sendInternal({ kind: 'streamRule', tabId, key: m.key }).then(() => undefined);
}

/** Poll recorded observations until byte-range support shows up, then enable the slider on that row. */
export function armSeekPolling(tabId: number, m: MediaItem, makeSlider: () => HTMLInputElement | null): void {
  let tries = 0;
  const tick = async (): Promise<void> => {
    const slider = makeSlider();
    if (!slider || !slider.isConnected) return; // row re-rendered away: polling ends with it
    const r = await sendInternal<{ ok?: boolean; acceptRanges?: boolean }>({ kind: 'probeRange', tabId, key: m.key });
    if (r?.acceptRanges) {
      slider.disabled = false;
      slider.removeAttribute('aria-disabled');
      return;
    }
    if (++tries < 6) setTimeout(tick, 800);
  };
  void tick();
}

/**
 * Seek bar inside a progressive video cell. It lives INSIDE the cell so its coordinates belong to the
 * 94px strip - appended to the row it floats against whatever positioned ancestor the popup has, which is
 * how the bars ended up painted over the images grid. Enabled once ranges were observed for that asset.
 */
function ensureVideoSeek(tabId: number, m: MediaItem, row: HTMLElement, rangedKnown: boolean): void {
  const cell = row.querySelector<HTMLElement>('.pv-cell');
  if (!cell || cell.querySelector('.pv-vseek')) return;
  const slider = document.createElement('input');
  slider.type = 'range';
  slider.className = 'pv-seek pv-vseek';
  slider.min = '0';
  slider.max = '0';
  // Continuous values: the thumb must ride the same position as the painted fill, not jump whole seconds.
  slider.step = 'any';
  slider.value = '0';
  slider.setAttribute('aria-label', 'Seek in preview');
  const seekable = canSeek(rangedKnown);
  slider.disabled = !seekable;
  if (!seekable) slider.setAttribute('aria-disabled', 'true');
  cell.append(slider);
  if (!seekable) armSeekPolling(tabId, m, () => slider);

  const el = getMedia(m.key);
  const time = timeOf(row);
  if (!el || slider.dataset.wired) return;
  slider.dataset.wired = '1';
  const sync = (): void => {
    const duration = el.duration || 0;
    slider.max = String(duration);
    if (document.activeElement !== slider) slider.value = String(el.currentTime);
    if (time) time.textContent = mmss(el.currentTime);
    paintSeek(slider, el.currentTime, duration);
  };
  el.addEventListener('timeupdate', sync);
  el.addEventListener('durationchange', sync);
  slider.addEventListener('input', () => {
    if (slider.disabled) return;
    el.currentTime = Number(slider.value) || 0;
    paintSeek(slider, el.currentTime, el.duration || 0);
  });
  sync();
}

function wireAudioSeek(tabId: number, m: MediaItem, row: HTMLElement, el: HTMLMediaElement): void {
  const slider = row.querySelector<HTMLInputElement>('.pv-seek');
  const time = timeOf(row);
  if (!slider || slider.dataset.wired) return;
  slider.dataset.wired = '1';
  if (slider.disabled) armSeekPolling(tabId, m, () => slider);
  const sync = (): void => {
    const duration = el.duration || 0;
    slider.max = String(duration);
    if (document.activeElement !== slider) slider.value = String(el.currentTime);
    if (time) time.textContent = mmss(el.currentTime);
    paintSeek(slider, el.currentTime, duration);
  };
  el.addEventListener('timeupdate', sync);
  el.addEventListener('durationchange', sync);
  slider.addEventListener('input', () => {
    if (slider.disabled) return;
    el.currentTime = Number(slider.value) || 0;
    paintSeek(slider, el.currentTime, el.duration || 0);
    if (time) time.textContent = mmss(el.currentTime);
  });
  sync();
}

/** Video cell preview: muted looping preview on hover, sound-only playback on click — Prism's own bar, never native chrome. */
export async function playVideoPreview(tabId: number, m: MediaItem, opts: { muted: boolean; ranged?: boolean }): Promise<void> {
  const row = rowOf(m.key);
  const body = row ? cellBodyOf(row) : null;
  if (!row || !body || !hoverPlayable(m)) return;

  let el = getMedia(m.key) as HTMLVideoElement | undefined;
  if (!el) {
    el = document.createElement('video');
    el.muted = true;
    el.playsInline = true;
    el.loop = true;
    // Image links, frames and scripts honour `referrerpolicy`; media elements are not in that list, so on
    // engines that skip it here the request falls back to the browser's default referrer - this popup's bare
    // origin, never a page address. Header rules write an explicit Referer where a stream needs one anyway.
    el.setAttribute('referrerpolicy', 'no-referrer');
    wireCommon(el, m.key, m, () => stopVideo(m.key));
    storeMedia(m.key, el);
  }
  // A status refresh can replace the row markup while the registry keeps the element: re-attach it into
  // the current cell, otherwise playback continues invisibly with no way to see or stop it.
  if (el.parentElement !== body) body.replaceChildren(el);

  transition({ type: 'play', key: m.key });
  // Header replay must exist before the first byte leaves: `el.src = m.url` below starts the request.
  await armStreamRule(tabId, m);
  el.muted = opts.muted;
  // Never native player chrome: the strip has its own time readout and seek bar, and the browser's control
  // overlay (pause / volume / fullscreen) covers the preview the row exists to show.
  el.controls = false;
  el.loop = opts.muted;
  if (!el.src) el.src = m.url;
  try {
    await el.play();
    row.classList.add('live');
  } catch {
    showGlyphFallback(row, m);
    setActivePlaybackKey(null);
    return;
  }
  // Fire-and-forget: enabling seek must never block this click path.
  ensureVideoSeek(tabId, m, row, opts.ranged === true);
}

function stopVideo(key: string): void {
  stopNode(key);
  const row = rowOf(key);
  if (row) row.classList.remove('live');
  if (activePlaybackKey() === key) setActivePlaybackKey(null);
}

/**
 * The second click on a playing strip takes sound off and hands it back to its **silent looping** preview.
 * It has to keep playing: Chrome sends no pointerover for a pointer already inside the cell, so stopping
 * here left the strip frozen on one frame while looking interactive.
 */
export async function returnToSilentLoop(tabId: number, m: MediaItem): Promise<void> {
  const row = rowOf(m.key);
  const el = getMedia(m.key) as HTMLVideoElement | undefined;
  if (!row || !el) return;
  el.muted = true;
  el.loop = true;
  el.controls = false;
  await armStreamRule(tabId, m);
  try {
    await el.play();
    row.classList.add('live');
  } catch {
    row.classList.remove('live');
    setActivePlaybackKey(null);
    showGlyphFallback(row, m);
    return;
  }
  ensureVideoSeek(tabId, m, row, !!m.ranged);
}

/** Audio row preview: play/pause toggle; the seek slider follows observed Range support. */
/** Audio rows carry their own state marker; status re-renders replace the markup, only attributes survive them. */
function paintAudioFace(key: string, playing: boolean): void {
  const row = rowOf(key);
  if (!row) return;
  const controls = row.querySelector<HTMLElement>('.pv-audio');
  const button = row.querySelector<HTMLButtonElement>('button[data-act="play-audio"]');
  const label = playing ? 'Pause preview' : 'Play preview';
  if (controls) controls.dataset.playing = playing ? '1' : '0';
  if (!button) return;
  button.innerHTML = playing ? icons.pause(12) : icons.play(12);
  button.setAttribute('aria-label', label);
  button.title = label;
}

export async function playAudioPreview(tabId: number, m: MediaItem): Promise<void> {
  const row = rowOf(m.key);
  if (!row || m.kind !== 'audio') return;

  let el = getMedia(m.key) as HTMLAudioElement | undefined;
  if (!el) {
    const created = document.createElement('audio');
    el = created;
    created.setAttribute('referrerpolicy', 'no-referrer'); // same origin-hygiene reason as video cells above
    wireCommon(created, m.key, m, () => pauseAudio(m.key));
    storeMedia(m.key, created);
    // Any pause ends the row's playing state - our own pause, the registry stopping it because another
    // preview took over, or the engine ending the file. One listener keeps the button honest for all three.
    created.addEventListener('pause', () => {
      if (created.paused) paintAudioFace(m.key, false);
    });
    // No visible box for audio: the engine element lives in the registry, unattached by design.
  }

  if (!el.paused) {
    transition({ type: 'pause', key: m.key });
    el.pause();
    row.classList.remove('live');
    paintAudioFace(m.key, false);
    return;
  }

  transition({ type: 'play', key: m.key });
  await armStreamRule(tabId, m); // installed before src, so a gating CDN sees the replayed Referer
  if (!el.src) el.src = m.url;
  try {
    await el.play();
    row.classList.add('live');
    paintAudioFace(m.key, true);
  } catch {
    showGlyphFallback(row, m);
    setActivePlaybackKey(null);
    return;
  }
  wireAudioSeek(tabId, m, row, el);
}

function pauseAudio(key: string): void {
  stopNode(key);
  const row = rowOf(key);
  if (row) row.classList.remove('live');
  paintAudioFace(key, false);
  if (activePlaybackKey() === key) setActivePlaybackKey(null);
}

/** Policy-driven stop used by swap events and teardown: releases whatever is playing. */
export function stopActivePreview(): void {
  const key = activePlaybackKey();
  if (!key) return;
  transition({ type: 'stop', key });
}

/** Hover preview ends when the pointer leaves the cell (only if it was the muted hover loop). */
export function endHoverPreview(key: string): void {
  const el = getMedia(key);
  if (!el || !el.muted) return;
  stopNode(key);
  const row = rowOf(key);
  if (row) row.classList.remove('live');
  if (activePlaybackKey() === key) setActivePlaybackKey(null);
}
