import { describe, expect, it } from 'vitest';
import { PREVIEWS_KEY, normalizePreviewPrefs } from '../src/shared/preview-prefs';

describe('normalizePreviewPrefs', () => {
  it('defaults images on for an empty or broken payload', () => {
    expect(normalizePreviewPrefs(undefined)).toEqual({ showImages: true });
    expect(normalizePreviewPrefs(null)).toEqual({ showImages: true });
    expect(normalizePreviewPrefs('nonsense')).toEqual({ showImages: true });
    expect(normalizePreviewPrefs(7)).toEqual({ showImages: true });
  });

  it('keeps real booleans both ways', () => {
    expect(normalizePreviewPrefs({ showImages: false })).toEqual({ showImages: false });
    expect(normalizePreviewPrefs({ showImages: true })).toEqual({ showImages: true });
  });

  it('ignores non-boolean values and keeps the base', () => {
    expect(normalizePreviewPrefs({ showImages: 'false' }, { showImages: false })).toEqual({ showImages: false });
    expect(normalizePreviewPrefs({ showImages: 1 }, { showImages: false })).toEqual({ showImages: false });
    expect(normalizePreviewPrefs({ showImages: null })).toEqual({ showImages: true });
  });

  it('ignores keys shaped like CaptureSettings fields', () => {
    expect(normalizePreviewPrefs({ captureEnabled: false, minSize: 'x', excludedSites: ['a'] })).toEqual({ showImages: true });
    expect(normalizePreviewPrefs({ showImages: false, bypassKey: 'alt' })).toEqual({ showImages: false });
  });

  it('preserves a stored value when a partial patch omits it', () => {
    const base = { showImages: false };
    expect(normalizePreviewPrefs({}, base)).toEqual(base);
    expect(normalizePreviewPrefs({ showImages: true }, base)).toEqual({ showImages: true });
  });

  it('uses its own storage key', () => {
    expect(PREVIEWS_KEY).toBe('prism.previews');
  });
});
