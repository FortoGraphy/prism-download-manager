/**
 * Thin playback engine for popup previews. All decisions come from `playback-policy.ts`; all node
 * identity lives in `playback.ts`. Everything here is best effort: any failure ends by replacing the
 * cell contents with the plain kind glyph and stopping — never a retry loop, never a blocked list.
 */
import { sendInternal } from '../shared/api';
import { icons } from '../shared/icons';
import type { MediaItem } from '../shared/media';
import { activePlaybackKey, getMedia, setActivePlaybackKey, storeMedia } from './playback';
import { applyPlayback, hoverPlayable } from './playback-policy';

const mmss = (t: number): string => {
  if (!isFinite(t) || t < 0) return '0:00';
  const s = Math.floor(t % 60);
  return `${Math.floor(t / 60)}:${String(s).padStart(2, '0')}`;
};

const rowOf = (key: string): HTMLElement | null => document.querySelector<HTMLElement>(`.media[data-key="${CSS.escape(key)}"]`);
const cellBodyOf = (row: HTMLElement): HTMLElement | null => row.querySelector<HTMLElement>('.pv-body');
const timeOf = (row: HTMLElement): HTMLElement | null => row.querySelector<HTMLElement>('.pv-time');

/** A row whose media stopped working: kind glyph inside the same geometry, marked as a fallback. */
export function showGlyphFallback(row: HTMLElement, m: MediaItem): void {
  const body = cellBodyOf(row);
  const glyph = m.kind === 'audio' ? icons.audio(20) : m.kind === 'hls' || m.kind === 'dash' ? icons.stream(20) : icons.film(20);
  if (body) body.innerHTML = `<span class="pv-glyph" data-fallback="1">${glyph}</span>`;
}

function stopNode(key: string): void {
  const el = getMedia(key);
  if (!el) return;
  try {
    el.pause();
  } catch {
    /* already gone */
  }
}

/** Apply one policy event and run its effects against live nodes. */
function transition(event: Parameters<typeof applyPlayback>[1]): string | null {
  const res = applyPlayback({ active: activePlaybackKey() }, event);
  for (const e of res.effects) stopNode(e.key);
  setActivePlaybackKey(res.state.active);
  return res.state.active;
}

function wireCommon(el: HTMLMediaElement, key: string, m: MediaItem, onFail: () => void): void {
  el.dataset.key = key;
  el.preload = 'metadata';
  el.src = m.url;
  // One failure is enough: signed/expiring/404 assets fall back to the kind glyph (spec anti-goal).
  el.addEventListener('error', () => {
    const row = rowOf(key);
    if (row) showGlyphFallback(row, m);
    onFail();
  });
  el.addEventListener('stalled', () => {
    const row = rowOf(key);
    if (row) showGlyphFallback(row, m);
    onFail();
  });
}

/** Lazy Range probe (background does the fetch and remembers the answer for this tab). */
async function probeRanged(
  tabId: number,
  m: MediaItem,
  slider: HTMLInputElement | null,
  onResult?: (key: string, ok: boolean) => void,
): Promise<boolean> {
  const r = await sendInternal<{ ok?: boolean; acceptRanges?: boolean }>({
    kind: 'probeRange',
    tabId,
    key: m.key,
    url: m.url,
    ...(m.headers?.Referer ? { referer: m.headers.Referer } : {}),
  });
  const ok = !!r?.acceptRanges;
  onResult?.(m.key, ok);
  if (slider && ok) {
    slider.disabled = false;
    slider.removeAttribute('aria-disabled');
  }
  return ok;
}

/** Video cell preview: muted loop from hover, unmuted + controls from a click. */
export async function playVideoPreview(tabId: number, m: MediaItem, opts: { muted: boolean; onRange?: (key: string, ok: boolean) => void }): Promise<void> {
  const row = rowOf(m.key);
  const body = row ? cellBodyOf(row) : null;
  if (!row || !body || !hoverPlayable(m)) return;

  let el = getMedia(m.key) as HTMLVideoElement | undefined;
  if (!el) {
    el = document.createElement('video');
    el.muted = true;
    el.playsInline = true;
    el.loop = true;
    wireCommon(el, m.key, m, () => stopVideo(m.key));
    storeMedia(m.key, el);
    body.replaceChildren(el);
  }
  transition({ type: 'play', key: m.key });
  el.muted = opts.muted;
  el.controls = !opts.muted;
  el.loop = opts.muted;
  try {
    await el.play();
    row.classList.toggle('live', true);
  } catch {
    showGlyphFallback(row, m);
    setActivePlaybackKey(null);
  }
  if (opts.muted) void ensureVideoSeek(tabId, m, row, opts.onRange);
}

function stopVideo(key: string): void {
  stopNode(key);
  const row = rowOf(key);
  if (row) row.classList.remove('live');
  if (activePlaybackKey() === key) setActivePlaybackKey(null);
}

/** Seek bar inside a progressive video cell; enabled only after the Range probe says yes. */
async function ensureVideoSeek(tabId: number, m: MediaItem, row: HTMLElement, onResult?: (key: string, ok: boolean) => void): Promise<void> {
  if (row.querySelector('.pv-vseek')) return;
  const slider = document.createElement('input');
  slider.type = 'range';
  slider.className = 'pv-seek pv-vseek';
  slider.min = '0';
  slider.max = '0';
  slider.step = '1';
  slider.value = '0';
  slider.disabled = true;
  slider.setAttribute('aria-disabled', 'true');
  slider.setAttribute('aria-label', 'Seek in preview');
  row.append(slider);
  const ok = await probeRanged(tabId, m, slider, onResult);
  const el = getMedia(m.key);
  if (!ok || !el) {
    slider.remove();
    return;
  }
  const time = timeOf(row);
  const sync = (): void => {
    slider.max = String(Math.floor(el.duration || 0));
    if (!slider.matches(':active') && document.activeElement !== slider) slider.value = String(Math.floor(el.currentTime));
    if (time) time.textContent = mmss(el.currentTime);
  };
  el.addEventListener('timeupdate', sync);
  slider.addEventListener('input', () => {
    el.currentTime = Number(slider.value) || 0;
  });
  sync();
}

/** Audio row preview: play/pause toggle with a disabled seek until Range is observed. */
export async function playAudioPreview(tabId: number, m: MediaItem, opts: { onRange?: (key: string, ok: boolean) => void } = {}): Promise<void> {
  const row = rowOf(m.key);
  if (!row || m.kind !== 'audio') return;
  const button = row.querySelector<HTMLButtonElement>('button[data-act="play-audio"]');

  let el = getMedia(m.key) as HTMLAudioElement | undefined;
  if (!el) {
    el = document.createElement('audio');
    wireCommon(el, m.key, m, () => pauseAudio(m.key, button));
    storeMedia(m.key, el);
    // No visible media box for audio: the engine element rides unattached, playback continues via registry.
  }
  const slider = row.querySelector<HTMLInputElement>('.pv-seek');
  const time = timeOf(row);

  if (!el.paused) {
    transition({ type: 'pause', key: m.key });
    el.pause();
    row.classList.remove('live');
    if (button) button.innerHTML = icons.play(12);
    return;
  }

  transition({ type: 'play', key: m.key });
  try {
    await el.play();
    row.classList.add('live');
    if (button) button.innerHTML = icons.pause(12);
  } catch {
    showGlyphFallback(row, m);
    setActivePlaybackKey(null);
    return;
  }

  const ok = slider ? (slider.disabled ? await probeRanged(tabId, m, slider, opts.onRange) : true) : false;
  const sync = (): void => {
    if (slider) {
      slider.max = String(Math.floor(el.duration || 0));
      if (document.activeElement !== slider) slider.value = String(Math.floor(el.currentTime));
    }
    if (time) time.textContent = mmss(el.currentTime);
  };
  el.addEventListener('timeupdate', sync, { once: !ok });
  if (ok && slider && !slider.dataset.wired) {
    slider.dataset.wired = '1';
    slider.addEventListener('input', () => {
      el.currentTime = Number(slider.value) || 0;
    });
    el.addEventListener('timeupdate', sync);
  }
  sync();
}

function pauseAudio(key: string, button: HTMLButtonElement | null): void {
  stopNode(key);
  const row = rowOf(key);
  if (row) row.classList.remove('live');
  if (button) button.innerHTML = icons.play(12);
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
  const row = document.querySelector<HTMLElement>(`.media[data-key="${CSS.escape(key)}"]`);
  if (row) row.classList.remove('live');
  if (activePlaybackKey() === key) setActivePlaybackKey(null);
}
