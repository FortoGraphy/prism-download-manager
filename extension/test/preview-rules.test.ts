import { describe, expect, it } from 'vitest';
import { MAX_HEADER_RULES, buildModifyHeadersRule, lruPlace, nextRuleId, tableDrop } from '../src/background/preview-headers';

describe('buildModifyHeadersRule', () => {
  it('pins the rule to the exact asset url - the popup is the request initiator, not the page', () => {
    const r = buildModifyHeadersRule(7, 'https://cdn.gallery.test/a/pic.jpg', 'https://gallery.test/album/42');
    expect(r.id).toBe(7);
    expect(r.action.type).toBe('modifyHeaders');
    expect(r.action.requestHeaders).toEqual([{ header: 'Referer', operation: 'set', value: 'https://gallery.test/album/42' }]);
    expect(r.condition.requestDomains).toEqual(['cdn.gallery.test']);
    // initiatorDomains matches the *initiator* document, and preview bytes load inside the popup document
    // (a chrome-extension/moz-extension initiator): a page-domain scoped rule can never fire for them.
    expect(r.condition.initiatorDomains).toBeUndefined();
    // Exact URL, not a host wildcard: only this asset gets its Referer rewritten, from any context.
    expect(r.condition.regexFilter!).toBe('^https?://cdn\\.gallery\\.test/a/pic\\.jpg$');
    expect(r.condition.resourceTypes).toContain('image');
    expect(r.priority).toBe(1);
  });

  it('escapes signature-style query characters so a signed path cannot match other files', () => {
    const r = buildModifyHeadersRule(8, 'https://cdn.test/a/b.mp4?sig=1.2&x=a*b', 'https://site.test/watch');
    expect(r.condition.regexFilter!).toBe('^https?://cdn\\.test/a/b\\.mp4\\?sig\\=1\\.2\\&x\\=a\\*b$');
  });

  it('keeps bracketed IPv6 hosts out of RE2 character classes', () => {
    const r = buildModifyHeadersRule(9, 'http://[::1]:8080/media/v.mp4', 'http://example.test/page');
    expect(r.condition.regexFilter!).toBe('^https?://\\[\\:\\:1\\]\\:8080/media/v\\.mp4$');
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

describe('nextRuleId', () => {
  it('picks the lowest free id inside the cap', () => {
    expect(nextRuleId([])).toBe(1);
    expect(nextRuleId([1, 2, 5])).toBe(3);
    expect(nextRuleId([2, 3, 4], 4)).toBe(1);
  });

  it('says no when every id in the cap is live - callers must evict explicitly, never spin', () => {
    const full = Array.from({ length: MAX_HEADER_RULES }, (_, i) => i + 1);
    expect(nextRuleId(full)).toBeNull();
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

  it('reports nothing when releasing an unknown id', () => {
    const noop = tableDrop([2], new Set([2]), 99);
    expect(noop.order).toEqual([2]);
    expect([...noop.live]).toEqual([2]);
  });

  it('allocates far more rules than the cap allows by evicting - the manager loop must never spin', () => {
    let order: number[] = [];
    let live = new Set<number>();
    for (let i = 0; i < 25 * MAX_HEADER_RULES; i++) {
      let id = nextRuleId([...live]);
      if (id === null) {
        // Full table: the manager drops the least recently used rule and reuses its id.
        const victim = order[0];
        if (victim === undefined) throw new Error('full LRU table without an eviction candidate');
        const dropped = tableDrop(order, live, victim);
        order = dropped.order;
        live = dropped.live;
        id = victim;
      }
      order = lruPlace(order, id).ids;
      live.add(id);
      expect(live.size).toBeLessThanOrEqual(MAX_HEADER_RULES);
    }
    expect(order.length).toBe(MAX_HEADER_RULES);
  });
});
