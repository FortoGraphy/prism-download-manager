import { describe, expect, it } from 'vitest';
import type { CaptureSettings } from '../src/shared/protocol';
import { DEFAULT_SETTINGS } from '../src/shared/settings';
import { PREVIEW_OFF, parseAcceptRanges, previewGate } from '../src/background/previews';
import { recordedRanges } from '../src/shared/preview-policy';

const s = (over: Partial<CaptureSettings>): CaptureSettings => ({ ...DEFAULT_SETTINGS, ...over });

describe('previewGate', () => {
  it('allows ordinary pages with a reason string', () => {
    const d = previewGate('https://blog.example/index.html', ['https://cdn.blog.example/a.jpg'], s({}));
    expect(d.allowed).toBe(true);
    expect(typeof d.reason).toBe('string');
    expect(d.reason.length).toBeGreaterThan(0);
  });

  it('refuses hosts matched by user-excluded patterns', () => {
    const st = s({ excludedSites: ['private.test'] });
    expect(previewGate('https://private.test/page', [], st)).toEqual({ allowed: false, reason: PREVIEW_OFF });
    expect(previewGate('https://a.private.test/', [], st).allowed).toBe(false);
  });

  it('applies subdomain semantics like siteMatches does', () => {
    const st = s({ excludedSites: ['*.corp.test'] });
    expect(previewGate('https://intranet.corp.test/x', [], st).allowed).toBe(false);
    expect(previewGate('https://other.test/x', [], st).allowed).toBe(true);
  });

  it('refuses account-lock sites for the page URL and for asset URLs', () => {
    expect(previewGate('https://www.instagram.com/p/abc/', [], s({})).allowed).toBe(false);
    expect(previewGate('https://social.test/feed', ['https://fb.watch/xyz/hero.jpg'], s({})).allowed).toBe(false);
  });

  it('treats any matching target as refusal, mirroring isExcluded', () => {
    const urls = ['https://ok.test/a.png', 'https://cdn.private.test/b.png', 'https://ok.test/c.png'];
    const d = previewGate('https://shop.test/product', urls, s({ excludedSites: ['private.test'] }));
    expect(d).toEqual({ allowed: false, reason: PREVIEW_OFF });
  });
});

describe('parseAcceptRanges', () => {
  it('trusts partial-content status alone', () => {
    expect(parseAcceptRanges(206, undefined)).toBe(true);
  });

  it('reads an advertised header on full responses too', () => {
    expect(parseAcceptRanges(200, { 'accept-ranges': 'bytes' })).toBe(true);
    expect(parseAcceptRanges(200, { 'Accept-Ranges': 'BYTES' })).toBe(true);
    expect(parseAcceptRanges(200, { 'ACCEPT-RANGES': 'Bytes' })).toBe(true);
  });

  it('says no without a header and ignores junk values', () => {
    expect(parseAcceptRanges(200, {})).toBe(false);
    expect(parseAcceptRanges(200, undefined)).toBe(false);
    expect(parseAcceptRanges(200, { 'content-type': 'image/png' })).toBe(false);
    expect(parseAcceptRanges(200, { 'accept-ranges': '' })).toBe(false);
    expect(parseAcceptRanges(500, { 'accept-ranges': 'none-ish' })).toBe(false);
  });
});

describe('recordedRanges', () => {
  it('maps media keys to observed Range support, skipping items that never answered with ranges', () => {
    const map = recordedRanges([
      { key: 'a', kind: 'audio', url: 'u1', ranged: true },
      { key: 'b', kind: 'video', url: 'u2' },
      { key: 'c', kind: 'hls', url: 'u3', ranged: true },
    ]);
    expect(map).toEqual({ a: true });
  });
});
