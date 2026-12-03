import { describe, expect, it } from 'vitest';
import { icons } from '../src/shared/icons';
import { type MediaItem } from '../src/shared/media';
import { type LoadRect, type QualityOption, type TileState, computeLoadQueue, glyphMarkup, renderAudioRowControls, renderImagesBand, renderPreviewOff, renderQualityControl, renderVideoCell, settleAction } from '../src/popup/preview-view';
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
  it('makes the strip itself the control - hover previews silently, clicking turns sound on', () => {
    const html = renderVideoCell(item({ key: 'k1', url: 'https://cdn.test/a/b/v720.mp4' }), 'https://cdn.test/a/b/cover.jpg');
    expect(html).toContain('class="pv-cell"');
    expect(html).toContain('data-key="k1"');
    expect(html).toContain('data-src="https://cdn.test/a/b/v720.mp4"');
    // The click act rides on the cell: no separate play button, because hovering already starts the loop.
    expect(html).toContain('data-act="play"');
    expect(html).not.toContain('<button');
    // Progressive cells carry their own time readout beside the seek bar.
    expect(html).toContain('class="pv-time pv-vtime"');
    expect(html).toContain('<img class="pv-img" data-src="https://cdn.test/a/b/cover.jpg"');
    // src-less in the builder: the queue is what assigns src, so nothing loads outside the concurrency cap.
    expect(html).not.toContain('<img class="pv-img" src=');
  });

  it('falls back to the kind glyph markup when no poster is known', () => {
    const html = renderVideoCell(item({ key: 'k2', url: 'https://cdn.test/x.mp4' }));
    expect(html).toContain('data-fallback');
    expect(html).not.toContain('<img');
  });

  it('offers no player for manifest streams — poster image and tooltip only', () => {
    const hls = renderVideoCell(item({ key: 'h', url: 'https://cdn.test/master.m3u8', kind: 'hls', streamKind: 'hls' }), 'https://cdn.test/poster.jpg');
    expect(hls).toContain('data-kind="hls"');
    expect(hls).toContain('<img class="pv-img" data-src="https://cdn.test/poster.jpg"');
    expect(hls).not.toContain('data-act');
    expect(hls).not.toContain('pv-vtime');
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
  it('carries the row key on the play button - a click must resolve to exactly one media item', () => {
    const html = renderAudioRowControls('https://cdn.test/a/track.mp3', true);
    expect(html).toContain('data-act="play-audio" data-key="https://cdn.test/a/track.mp3"');
    // Continuous values keep the thumb in sync with the painted fill instead of jumping whole seconds.
    expect(html).toContain('step="any"');
  });

  it('orders the controls as play, bar, time - the bar sits beside the button, not under it', () => {
    const html = renderAudioRowControls('k', true);
    const at = (needle: string): number => html.indexOf(needle);
    expect(at('data-act="play-audio"')).toBeLessThan(at('class="pv-seek"'));
    expect(at('class="pv-seek"')).toBeLessThan(at('class="pv-time"'));
  });

  it('disables the seek control until Range support is observed', () => {
    const off = renderAudioRowControls('k', false);
    expect(off).toContain('data-act="play-audio"');
    expect(off).toContain('class="pv-seek"');
    expect(off).toContain('aria-disabled="true"');
    expect(off).toContain('disabled');
    const on = renderAudioRowControls('k', true);
    expect(on).not.toContain('aria-disabled="true"');
    expect(on).not.toContain('disabled');
  });

  it('renders the pause face while its own row owns playback - a refresh must not show "stopped"', () => {
    // The popup rebuilds this markup during audio playback; without the playing flag the button flipped back to ▶
    // and the accent styling never matched, so a playing row looked stopped.
    const playing = renderAudioRowControls('k', true, true);
    expect(playing).toContain('data-playing="1"');
    expect(playing).toContain(icons.pause(12));
    expect(playing).toContain('aria-label="Pause preview"');
    const idle = renderAudioRowControls('k', true);
    expect(idle).toContain('data-playing="0"');
    expect(idle).toContain(icons.play(12));
    expect(idle).toContain('aria-label="Play preview"');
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
    // Tiles are URL-carrying but src-less: the queue assigns src, so nothing fetches outside the cap.
    // `no-referrer`: without it Chromium would send this popup's own address as Referer for every thumbnail.
    expect(html).toContain('<img alt="" decoding="async" data-src="https://cdn.test/a.png" referrerpolicy="no-referrer" data-state="pending">');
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
  it('caps concurrent loads and preserves visibility order', () => {
    expect(computeLoadQueue(rects('a', 'b', 'c', 'd', 'e', 'f', 'g'), 0)).toEqual(['a', 'b', 'c', 'd', 'e', 'f']);
    expect(computeLoadQueue(rects('a', 'b', 'c'), 5)).toEqual(['a']);
    expect(computeLoadQueue(rects('a', 'b'), 6)).toEqual([]);
  });

  it('skips invisible entries and nodes with a request already in flight', () => {
    const mixed: LoadRect[] = [
      { key: 'a', visible: false },
      { key: 'b', visible: true },
      { key: 'c', visible: true, claimed: true },
    ];
    expect(computeLoadQueue(mixed, 0)).toEqual(['b']);
  });

  it('loads freshly rendered nodes again - a status refresh replaces markup, and no key set may veto it', () => {
    const first: LoadRect[] = [
      { key: 'x', visible: true },
      { key: 'y', visible: true },
    ];
    expect(computeLoadQueue(first, 0)).toEqual(['x', 'y']);
    // Same keys after a re-render: brand new `<img>` nodes that fetched nothing must be queued.
    const rebuilt: LoadRect[] = [
      { key: 'x', visible: true },
      { key: 'y', visible: true },
    ];
    expect(computeLoadQueue(rebuilt, 0)).toEqual(['x', 'y']);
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

describe('failure surfaces - posters vs tiles', () => {
  it('every preview failure shows the kind glyph the rows already used', () => {
    expect(glyphMarkup('video')).toContain('<span class="pv-glyph" data-fallback="1">');
    expect(glyphMarkup('audio')).toContain('data-fallback');
    expect(glyphMarkup('hls')).toContain('data-fallback');
    expect(glyphMarkup('dash')).not.toContain(glyphMarkup('video'));
  });

  it('a dead poster fills its cell with that glyph - never an empty box, and the image count is untouched', () => {
    // Posters live inside `.pv-cell`, so they are not tiles: dropping them would steal from the heading count.
    expect(settleAction('cell', 'failed')).toBe('glyph');
    expect(settleAction('cell', 'tiny')).toBe('glyph');
  });

  it('culled/dead TILES leave the grid; a node replaced by a refresh touches nothing at all', () => {
    expect(settleAction('tile', 'tiny')).toBe('drop');
    expect(settleAction('tile', 'failed')).toBe('drop');
    // A load whose tile was re-rendered away must not decrement the *new* generation's counter.
    expect(settleAction('gone', 'failed')).toBe('none');
    expect(settleAction('gone', 'tiny')).toBe('none');
    const ready: TileState = 'ready';
    expect(settleAction('cell', ready)).toBe('none');
    expect(settleAction('tile', ready)).toBe('none');
  });
});

describe('renderQualityControl (one row, every address the site fetched)', () => {
  const opts: QualityOption[] = [
    { key: 'https://cdn.test/hls/v1080.m3u8', label: '1080p', meta: 'HLS · 9 MB' },
    { key: 'https://cdn.test/hls/master.m3u8', label: 'master', meta: 'HLS' },
  ];

  it('renders nothing when there is only one address - nothing to choose', () => {
    expect(renderQualityControl('f', [{ key: 'a', label: '1080p' }], 'a')).toBe('');
    expect(renderQualityControl('f', [], 'a')).toBe('');
  });

  it('names the chosen copy on the chip and lists every address under its family key', () => {
    const html = renderQualityControl('fam|/hls|manifest', opts, opts[1]!.key);
    expect(html).toContain('class="pv-qual" data-open="0"');
    expect(html).toContain('data-act="quality"');
    expect(html).toContain('>master<i');
    expect(html).toContain('aria-haspopup="true"');
    expect(html).toContain('role="menuitemradio"');
    expect(html).toContain('data-act="pick" data-key="https://cdn.test/hls/v1080.m3u8" data-fam="fam|/hls|manifest"');
    expect(html.match(/data-current="1"/g)).toHaveLength(1);
    expect(html).toContain('data-current="1">master');
  });

  it('falls back to the best copy when a stored choice has left the page', () => {
    const html = renderQualityControl('f', opts, 'stale-key');
    expect(html).toContain('>1080p<i');
    expect(html.match(/data-current="1"/g)).toHaveLength(1);
  });

  it('rides the top-left of video strips and the head of an audio line, never over the seek bar', () => {
    const chip = renderQualityControl('f', opts, opts[0]!.key);
    const video = renderVideoCell(item({ key: 'v', url: 'https://cdn.test/x.mp4' }), undefined, chip);
    expect(video).toContain('class="pv-top"');
    expect(video.indexOf('pv-qual-btn')).toBeLessThan(video.indexOf('pv-vtime'));
    expect(video).toContain('data-act="play"'); // the strip stays the play control with a picker on it
    const manifest = renderVideoCell(item({ key: 'm', url: 'https://cdn.test/master.m3u8', kind: 'hls', streamKind: 'hls' }), 'https://cdn.test/p.png', chip);
    expect(manifest).not.toContain('data-act="play"'); // manifests are still never playable
    expect(manifest).toContain('data-act="pick"');
    expect(manifest.indexOf('pv-qual-btn')).toBeLessThan(manifest.indexOf('Stream manifest'));
    const audio = renderAudioRowControls('a', true, false, chip);
    expect(audio.indexOf('pv-qual-btn')).toBeLessThan(audio.indexOf('data-act="play-audio"'));
  });
});
