/**
 * Playback policy for popup previews — pure rules behind the DOM glue in `popup.ts`.
 *
 * Owner rule this encodes: **only one preview plays at any time across the list**, opening another stops
 * the previous one. The reducer never touches elements; it reports `{ type:'stop', key }` effects and the
 * caller runs them against the live nodes held in `playback.ts`.
 */
import type { MediaItem } from '../shared/media';

export interface PlaybackState {
  active: string | null;
}

export type PlaybackEvent = { type: 'play' | 'pause' | 'stop' | 'swap'; key: string };

export interface PlaybackResult {
  state: PlaybackState;
  effects: Array<{ type: 'stop'; key: string }>;
}

const idle: PlaybackState = { active: null };

export function applyPlayback(state: PlaybackState, event: PlaybackEvent): PlaybackResult {
  switch (event.type) {
    case 'play':
    case 'swap': {
      if (state.active === event.key) return { state, effects: [] };
      const effects = state.active ? [{ type: 'stop' as const, key: state.active }] : [];
      return { state: { active: event.key }, effects };
    }
    case 'pause':
      // Only the playing row answers a pause; other rows are already silent.
      return state.active === event.key ? { state: idle, effects: [] } : { state, effects: [] };
    case 'stop':
      // Stopping the live row releases it; stopping anything else changes nothing.
      return state.active === event.key ? { state: idle, effects: [{ type: 'stop', key: event.key }] } : { state, effects: [] };
  }
}

/** Seek is offered only after Range support was observed on that exact asset. */
export function canSeek(ranged: boolean): boolean {
  return ranged;
}

/** Attributes for the slider: disabled + announced as unavailable until Range is proven. */
export function seekAttrs(ranged: boolean): string {
  return ranged ? '' : ' disabled aria-disabled="true"';
}

/** Hover/muted-loop previews are limited to progressive video: manifests are never demuxed. */
export function hoverPlayable(m: MediaItem): boolean {
  return m.kind === 'video' && m.streamKind === 'direct';
}
