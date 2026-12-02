import { beforeEach, describe, expect, it } from 'vitest';
import { type MediaItem } from '../src/shared/media';
import {
  type LoadRect,
  computeLoadQueue,
  failKey,
  markLoaded,
  renderAudioRowControls,
  renderImagesBand,
  renderPreviewOff,
  renderVideoCell,
  resetKeys,
} from '../src/popup/preview-view';
import { activePlaybackKey, mountCell, setActivePlaybackKey } from '../src/popup/playback';

const item = (over: Partial<MediaItem> & { url: string }): MediaItem => ({
  key: over.key ?? over.url,
  kind: 'video',
  streamKind: 'direct',
  name: 'v.mp4',
  ts: 0,
  ...over,
});

describe('renderVideoCell', () => {
  it('wraps a progressive video row cell with play affordance and stable selectors', () => {
    const html = renderVideoCell(item({ key: 'k1', url: 'https://cdn.test/a/b/v720.mp4' }), 'https://cdn.test/a/b/cover.jpg');
    expect(html).toContain('class="pv-cell"');
    expect(html).toContain('data-key="k1"');
    expect(html).toContain('data-src="https://cdn.test/a/b/v720.mp4"');
    expect(html).toContain('data-act="play"');
    expect(html).toContain('<img class="pv-img" src="https://cdn.test/a/b/cover.jpg"');
    expect(html).toContain('loading="lazy"');
  });

  it('falls back to the kind glyph markup when no poster is known', () => {
    const html = renderVideoCell(item({ key: 'k2', url: 'https://cdn.test/x.mp4' }));
    expect(html).toContain('data-fallback');
    expect(html).not.toContain('<img');
  });

  it('offers no player for manifest streams — poster image and tooltip only', () => {
    const hls = renderVideoCell(item({ key: 'h', url: 'https://cdn.test/master.m3u8', kind: 'hls', streamKind: 'hls' }), 'https://cdn.test/poster.jpg');
    expect(hls).toContain('data-kind="hls"');
    expect(hls).toContain('<img class="pv-img" src="https://cdn.test/poster.jpg"');
    expect(hls).not.toContain('data-act="play"');
    expect(hls).toContain('Download in Prism');
  });

  it('escapes urls embedded in attributes', () => {
    const html = renderVideoCell(item({ key: 'k&3', url: 'https://cdn.test/a?x=1&y="<b>"' }));
    expect(html).toContain('data-key="k&amp;3"');
    expect(html).toContain('&lt;b&gt;');
    expect(html).not.toContain('"<b>"');
  });
});

describe('renderAudioRowControls', () => {
  it('disables the seek control until Range support is observed', () => {
    const off = renderAudioRowControls(false);
    expect(off).toContain('data-act="play-audio"');
    expect(off).toContain('class="pv-seek"');
    expect(off).toContain('aria-disabled="true"');
    expect(off).toContain('disabled');
    const on = renderAudioRowControls(true);
    expect(on).not.toContain('aria-disabled="true"');
    expect(on).not.toContain('disabled');
  });
});

describe('renderImagesBand', () => {
  it('renders one tile per image with a lazy img, name hint and download affordance', () => {
    const html = renderImagesBand([
      { key: 'a', url: 'https://cdn.test/a.png', name: 'Sunset bay' },
      { key: 'b', url: 'https://cdn.test/b.jpg', name: 'IMG_0204.jpg', alt: 'The bay at dusk' },
    ]);
    expect(html).toContain('class="imgs glass"');
    // The heading counter is addressable so culled tiles can be subtracted without a full re-render.
    expect(html).toContain('<span class="count" data-tile-count>2</span>');
    expect(html).toContain('data-act="tile" data-url="https://cdn.test/a.png"');
    expect(html).toContain('title="The bay at dusk"');
    expect(html).toContain('loading="lazy"');
    expect(html).toContain('>IMG_0204.jpg<');
    expect(html.match(/class="tile"/g)).toHaveLength(2);
  });

  it('omits the band entirely when there are no tiles', () => {
    expect(renderImagesBand([])).toBe('');
  });
});

describe('renderPreviewOff', () => {
  it('renders the refusal sentence verbatim with zero tiles or cells', () => {
    const html = renderPreviewOff('Prism is off on this site.');
    expect(html).toContain('data-preview-off');
    expect(html).toContain('Prism is off on this site.');
    expect(html).not.toContain('class="tile"');
    expect(html).not.toContain('pv-cell');
  });
});

const rects = (...keys: string[]): LoadRect[] => keys.map((key) => ({ key, visible: true }));

describe('computeLoadQueue', () => {
  beforeEach(() => resetKeys());

  it('caps concurrent loads and preserves visibility order', () => {
    expect(computeLoadQueue(rects('a', 'b', 'c', 'd', 'e', 'f', 'g'), 0)).toEqual(['a', 'b', 'c', 'd', 'e', 'f']);
    expect(computeLoadQueue(rects('a', 'b', 'c'), 5)).toEqual(['a']);
    expect(computeLoadQueue(rects('a', 'b'), 6)).toEqual([]);
  });

  it('skips invisible entries and already-settled keys on later calls', () => {
    const mixed: LoadRect[] = [
      { key: 'a', visible: false },
      { key: 'b', visible: true },
      { key: 'c', visible: true },
    ];
    expect(computeLoadQueue(mixed, 0)).toEqual(['b', 'c']);
    markLoaded('b');
    failKey('c');
    expect(computeLoadQueue(mixed, 0)).toEqual([]);
    resetKeys();
    expect(computeLoadQueue(mixed, 0)).toEqual(['b', 'c']);
  });
});

describe('playback registry tokens', () => {
  it('gives a cell one node token for its whole life', () => {
    const t1 = mountCell('v1');
    const again = mountCell('v1');
    expect(t1).toBeGreaterThan(0);
    expect(again).toBe(t1);
    expect(mountCell('v2')).not.toBe(t1);
  });

  it('tracks a single active key', () => {
    setActivePlaybackKey('x');
    expect(activePlaybackKey()).toBe('x');
    setActivePlaybackKey(null);
    expect(activePlaybackKey()).toBeNull();
  });
});
