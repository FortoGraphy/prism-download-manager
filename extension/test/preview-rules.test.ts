import { describe, expect, it } from 'vitest';
import { MAX_HEADER_RULES, buildModifyHeadersRule, lruPlace, tableClear, tableDrop } from '../src/background/preview-headers';

describe('buildModifyHeadersRule', () => {
  it('scopes an https asset to its request domain with a referer override', () => {
    const r = buildModifyHeadersRule(7, 'https://cdn.gallery.test/a/pic.jpg', 'https://gallery.test/album/42');
    expect(r.id).toBe(7);
    expect(r.action.type).toBe('modifyHeaders');
    expect(r.action.requestHeaders).toEqual([{ header: 'Referer', operation: 'set', value: 'https://gallery.test/album/42' }]);
    expect(r.condition.requestDomains).toEqual(['cdn.gallery.test']);
    expect(r.condition.regexFilter).toBe('^https?://cdn\\.gallery\\.test/.*');
    expect(r.condition.resourceTypes).toContain('image');
    expect(r.priority).toBe(1);
  });

  it('adds Origin only when one is given', () => {
    const plain = buildModifyHeadersRule(3, 'https://cdn.test/x.m4s', 'https://site.test/watch');
    expect(plain.action.requestHeaders).toHaveLength(1);
    const withOrigin = buildModifyHeadersRule(4, 'https://cdn.test/x.m3u8?t=2', 'https://site.test/watch', 'https://site.test');
    expect(withOrigin.action.requestHeaders).toEqual([
      { header: 'Referer', operation: 'set', value: 'https://site.test/watch' },
      { header: 'Origin', operation: 'set', value: 'https://site.test' },
    ]);
  });

  it('rejects unparseable urls without throwing into the caller', () => {
    expect(() => buildModifyHeadersRule(9, 'not a url', 'https://x.test/')).toThrow(/url/i);
  });
});

describe('table bookkeeping', () => {
  it('appends while below the cap and evicts the least recently used id at it', () => {
    let ids: number[] = [];
    for (let i = 1; i <= MAX_HEADER_RULES; i++) {
      const res = lruPlace(ids, i);
      expect(res.evict).toBeNull();
      ids = res.ids;
    }
    expect(ids).toHaveLength(MAX_HEADER_RULES);
    const over = lruPlace(ids, 99);
    expect(over.ids).toHaveLength(MAX_HEADER_RULES);
    expect(over.evict).toBe(1);
    expect(over.ids[over.ids.length - 1]).toBe(99);
  });

  it('moves an existing id to most-recent without evicting', () => {
    const res = lruPlace([5, 6, 7], 5);
    expect(res.evict).toBeNull();
    expect(res.ids).toEqual([6, 7, 5]);
  });

  it('drops a released id from both tables', () => {
    const r = tableDrop([2, 3, 4], new Set([2, 3, 4]), 3);
    expect(r.order).toEqual([2, 4]);
    expect(r.live.has(3)).toBe(false);
  });

  it('reports nothing when releasing an unknown id, and clears everything on teardown', () => {
    const noop = tableDrop([2], new Set([2]), 99);
    expect(noop.order).toEqual([2]);
    const cleared = tableClear();
    expect(cleared.order).toEqual([]);
    expect([...cleared.live]).toEqual([]);
  });
});
