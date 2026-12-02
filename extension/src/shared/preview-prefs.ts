/**
 * Extension-local preview preferences (`chrome.storage.local` key `prism.previews`).
 * Deliberately separate from app-synced CaptureSettings: app settings arrive as partial
 * payloads normalized with full replace + default fill (`background/state.ts`), so a
 * field riding along there would reset on every hello and flipping it in Options would
 * flip the whole object to `'local'`. Previews are an extension UI choice only.
 */
import { api } from './api';

export interface PreviewPrefs {
  /** List page images as a thumbnail band in the popup media section. */
  showImages: boolean;
}

export const PREVIEWS_KEY = 'prism.previews';

const DEFAULTS: PreviewPrefs = { showImages: true };

/** Validates a partial prefs payload, filling defaults. Unknown keys (CaptureSettings-shaped or not) are ignored. */
export function normalizePreviewPrefs(raw: unknown, base: PreviewPrefs = DEFAULTS): PreviewPrefs {
  const p = (raw && typeof raw === 'object' ? raw : {}) as Record<string, unknown>;
  return {
    showImages: typeof p.showImages === 'boolean' ? p.showImages : base.showImages,
  };
}

/** Reads stored prefs (defaults when nothing is stored yet). */
export async function loadPreviewPrefs(): Promise<PreviewPrefs> {
  try {
    const r = await api.storage.local.get(PREVIEWS_KEY);
    return normalizePreviewPrefs(r[PREVIEWS_KEY]);
  } catch {
    return { ...DEFAULTS };
  }
}

/** Merges a patch into stored prefs and persists it. */
export async function savePreviewPrefs(patch: Partial<PreviewPrefs>): Promise<PreviewPrefs> {
  const cur = await loadPreviewPrefs();
  const next = normalizePreviewPrefs(patch, cur);
  await api.storage.local.set({ [PREVIEWS_KEY]: next });
  return next;
}
