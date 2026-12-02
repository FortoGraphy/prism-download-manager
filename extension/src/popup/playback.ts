/**
 * Playback registry for popup previews — the piece that survives a status refresh.
 *
 * The popup re-renders its whole body whenever connection/capture state changes, which would destroy
 * a playing `<video>` mid-playback. Rule this module enforces: **cell node identity is keyed by media
 * key, not by render pass** (`mountCell` returns one token per key forever), and the live media element
 * for the active row lives HERE, outside the DOM tree the renderer replaces. While
 * `activePlaybackKey() !== null`, the renderer must patch counts/chips only and leave the active cell's
 * node alone.
 */
export interface MediaHeaders {
  Referer?: string;
  Origin?: string;
}

const tokens = new Map<string, number>();
const kinds = new Map<string, string>();
let seq = 0;
let activeKey: string | null = null;
const elements = new Map<string, HTMLMediaElement>();

/** Stable id for a row's preview cell: the first call mints it, every later call returns the same one. */
export function mountCell(key: string, kind?: string): number {
  let t = tokens.get(key);
  if (t === undefined) {
    t = ++seq;
    tokens.set(key, t);
  }
  if (kind) kinds.set(key, kind);
  return t;
}

/** Token for an already-mounted cell (no-op when unknown). */
export function touchCell(key: string): number | undefined {
  return tokens.get(key);
}

export function cellKind(key: string): string | undefined {
  return kinds.get(key);
}

/** Drop a cell whose media disappeared from the list. */
export function forgetCell(key: string): void {
  tokens.delete(key);
  kinds.delete(key);
  const el = elements.get(key);
  if (el) {
    try {
      el.pause();
      el.removeAttribute('src');
      el.load();
    } catch {
      /* detached element */
    }
    elements.delete(key);
  }
  if (activeKey === key) activeKey = null;
}

export function activePlaybackKey(): string | null {
  return activeKey;
}

export function setActivePlaybackKey(key: string | null): void {
  activeKey = key;
}

export function storeMedia(key: string, el: HTMLMediaElement): void {
  elements.set(key, el);
}

export function getMedia(key: string): HTMLMediaElement | undefined {
  return elements.get(key);
}

function releaseAll(): void {
  for (const [key, el] of [...elements]) {
    try {
      el.pause();
      el.removeAttribute('src');
      el.load();
    } catch {
      /* detached element */
    }
    elements.delete(key);
    void key;
  }
  activeKey = null;
}

/** Popup is going away (unload / navigation): stop everything we own and hand back teardown duties. */
export async function shutdownPlayback(teardown?: () => Promise<void>): Promise<void> {
  releaseAll();
  await teardown?.();
}

// Debug seam used by e2e checks and dev inspection: proves refreshes don't recreate live nodes.
interface PvDebug {
  activeKey: string | null;
  cells: Record<string, { nodeToken: number; kind: string | undefined }>;
}
type PvDebugApi = { (): PvDebug; stopAll: () => void };
declare global {
  // eslint-disable-next-line no-var
  var __pvDebug: PvDebugApi | undefined;
}
if (typeof globalThis !== 'undefined') {
  globalThis.__pvDebug = Object.assign(
    (): PvDebug => ({
      activeKey,
      cells: Object.fromEntries([...tokens].map(([k, t]) => [k, { nodeToken: t, kind: kinds.get(k) }])),
    }),
    {
      /** Freeze every element this registry owns and clear the active row: screenshots capture settled frames only. */
      stopAll: () => {
        for (const el of elements.values()) {
          try {
            el.pause();
          } catch {
            /* detached element */
          }
        }
        activeKey = null;
      },
    },
  );
}
