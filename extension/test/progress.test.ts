import { describe, expect, it } from 'vitest';
import { normalizeProgressItems, progressSectionHtml, shouldPollProgress, shouldShowProgress } from '../src/shared/progress';

const raw = (over: Record<string, unknown> = {}) => ({
  id: 'p1',
  fileName: 'ubuntu.iso',
  status: 'downloading',
  percent: 43.6,
  downloaded: 1_460_632_478,
  size: 3_350_074_491,
  speed: 2_516_582,
  etaSeconds: 751,
  detail: null,
  queue: null,
  error: null,
  finishedAt: null,
  ...over,
});

describe('normalizeProgressItems', () => {
  it('keeps valid rows and all known statuses', () => {
    const statuses = ['queued', 'connecting', 'downloading', 'retrying', 'paused', 'processing', 'completed', 'failed'];
    const items = normalizeProgressItems(statuses.map((status, i) => raw({ id: `p${i}`, status })));
    expect(items.map((i) => i.status)).toEqual(statuses);
    expect(items[0]).toMatchObject({ id: 'p0', fileName: 'ubuntu.iso', percent: 43.6, downloaded: 1_460_632_478, size: 3_350_074_491 });
  });

  it('ignores non-arrays, non-objects and rows with no usable status', () => {
    expect(normalizeProgressItems(undefined)).toEqual([]);
    expect(normalizeProgressItems(null)).toEqual([]);
    expect(normalizeProgressItems({ items: [raw()] })).toEqual([]);
    expect(normalizeProgressItems([null, 'x', 7, {}, { status: '' }, { status: '   ' }, { status: 42 }, { fileName: 'no-status.zip' }])).toEqual([]);
  });

  it('fills mistyped fields with safe defaults and clamps numbers', () => {
    const [bad, clamped] = normalizeProgressItems([
      {
        id: 7,
        fileName: 123,
        status: 'downloading',
        percent: 'lots',
        downloaded: -5,
        size: 'big',
        speed: NaN,
        etaSeconds: 'soon',
        detail: 5,
        queue: {},
        error: [],
        finishedAt: 'now',
      },
      raw({ id: 'p2', status: 'verifying', percent: 250, downloaded: Infinity, size: -1, speed: -3, etaSeconds: -1, finishedAt: 0 }),
    ]);
    expect(bad).toEqual({
      id: '',
      fileName: '',
      status: 'downloading',
      percent: null,
      downloaded: 0,
      size: null,
      speed: null,
      etaSeconds: null,
      detail: null,
      queue: null,
      error: null,
      finishedAt: null,
    });
    expect(clamped).toMatchObject({ id: 'p2', status: 'verifying', percent: 100, downloaded: 0, size: null, speed: null, etaSeconds: null, finishedAt: null });
  });
});

describe('progressSectionHtml', () => {
  it('falls back for an empty title and escapes file names and unknown status values', () => {
    const empty = progressSectionHtml(normalizeProgressItems([raw({ fileName: '' })]));
    expect(empty).toContain('title="Download">Download</span>');
    const html = progressSectionHtml(
      normalizeProgressItems([
        raw({ fileName: '<img src=x onerror=alert(1)>' }),
        raw({ id: 'p2', fileName: 'new.zip', status: '<script>x</script>', percent: null, downloaded: 0, size: null, speed: null, etaSeconds: null }),
      ]),
    );
    expect(html).toContain('&lt;img src=x onerror=alert(1)&gt;');
    expect(html).not.toContain('<img src=x');
    expect(html).toContain('&lt;script&gt;x&lt;/script&gt;');
    expect(html).not.toContain('<script>x</script>');
    expect(html).not.toContain('undefined');
  });

  it('renders unknown statuses and missing values without throwing', () => {
    const html = progressSectionHtml(normalizeProgressItems([{ id: 'u', fileName: 'x.bin', status: 'verifying', percent: null }]));
    expect(html).toContain('class="state "');
    expect(html).toContain('verifying');
    expect(html).not.toContain('undefined');
  });

  it('shows at most three rows and counts the rest, even for a huge list', () => {
    const items = normalizeProgressItems(
      Array.from({ length: 500 }, (_, i) => raw({ id: `p${i}`, fileName: `f${i}.bin`, status: 'downloading', percent: 10, downloaded: 100, size: 1000, speed: 50 })),
    );
    const html = progressSectionHtml(items);
    expect((html.match(/class="media dl"/g) ?? []).length).toBe(3);
    expect(html).toContain('<span class="count">500</span>');
    expect(html).toContain('+497 more');
    expect(html).toContain('class="rate"');
  });

  it('renders nothing for an empty list', () => {
    expect(progressSectionHtml([])).toBe('');
  });
});

describe('progress safety guards', () => {
  const items = normalizeProgressItems([raw()]);

  it('never shows stale rows after a disconnect', () => {
    expect(shouldShowProgress('connected', items)).toBe(true);
    for (const state of ['unknown', 'app_down', 'host_missing', 'error', undefined] as const) {
      expect(shouldShowProgress(state, items), String(state)).toBe(false);
    }
    expect(shouldShowProgress('connected', [])).toBe(false);
    expect(shouldShowProgress('connected', null)).toBe(false);
  });

  it('does not poll while disconnected, hidden or empty, and resumes when visible again', () => {
    expect(shouldPollProgress('connected', items, false)).toBe(true);
    expect(shouldPollProgress('app_down', items, false)).toBe(false);
    expect(shouldPollProgress('host_missing', items, false)).toBe(false);
    expect(shouldPollProgress('connected', items, true)).toBe(false);
    expect(shouldPollProgress('connected', [], false)).toBe(false);
    expect(shouldPollProgress('connected', null, false)).toBe(false);
  });
});
