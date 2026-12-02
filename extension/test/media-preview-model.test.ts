import { describe, expect, it } from 'vitest';
import { type ImageTile, IMAGE_TILE_CAP, MIN_IMAGE_PX, imageKey, keepDecodedImage, normalizeTiles } from '../src/shared/media-preview';

const img = (url: string, text?: string) => ({ url, kind: 'image', ...(text ? { text } : {}) });

describe('normalizeTiles', () => {
  it('keeps DOM order', () => {
    const tiles = normalizeTiles([img('https://cdn.test/a.jpg'), img('https://cdn.test/b.png'), img('https://cdn.test/c.webp')]);
    expect(tiles.map((t) => t.url)).toEqual(['https://cdn.test/a.jpg', 'https://cdn.test/b.png', 'https://cdn.test/c.webp']);
  });

  it('dedupes the same resolved URL, keeping the first entry', () => {
    const tiles = normalizeTiles([img('https://cdn.test/x.jpg?a=1', 'first alt'), img('https://cdn.test/x.jpg?a=1#v'), img('https://cdn.test/y.png')]);
    expect(tiles.map((t) => t.url)).toEqual(['https://cdn.test/x.jpg?a=1', 'https://cdn.test/y.png']);
    expect(tiles[0]?.name).toBe('first alt');
  });

  it('drops entries that are not images and unparseable URLs', () => {
    const tiles = normalizeTiles([{ url: 'https://cdn.test/v.mp4', kind: 'video' }, { url: 'mailto:nobody@nowhere', kind: 'image' }, img('https://cdn.test/ok.png')]);
    expect(tiles.map((t) => t.url)).toEqual(['https://cdn.test/ok.png']);
  });

  it('names tiles from alt text, falling back to the URL basename', () => {
    const named = normalizeTiles([img('https://cdn.test/DSC_0001.JPG?v=2', '  Sunset   over   the bay  ')]);
    expect(named[0]?.name).toBe('Sunset over the bay');
    const bare = normalizeTiles([img('https://cdn.test/photos/DSC_0001.JPG?v=2#a')]);
    expect(bare[0]?.name).toBe('DSC_0001.JPG');
    const long = normalizeTiles([img('https://cdn.test/a.png', 'x'.repeat(300))]);
    expect(long[0]?.name).toHaveLength(80);
  });

  it('caps at exactly IMAGE_TILE_CAP and leaves shorter lists alone', () => {
    const many = Array.from({ length: IMAGE_TILE_CAP + 25 }, (_, i) => img(`https://cdn.test/i${i}.png`));
    expect(normalizeTiles(many)).toHaveLength(IMAGE_TILE_CAP);
    expect(normalizeTiles(many)[IMAGE_TILE_CAP - 1]?.url).toBe('https://cdn.test/i59.png');
    const few = [img('https://cdn.test/a.png'), img('https://cdn.test/b.png')];
    expect(normalizeTiles(few)).toHaveLength(2);
    expect(normalizeTiles(many, { max: 3 })).toHaveLength(3);
  });
});

describe('imageKey / keepDecodedImage', () => {
  it('keys a tile by its resolved URL without the fragment', () => {
    expect(imageKey('https://cdn.test/a.png#v2')).toBe('https://cdn.test/a.png');
    expect(imageKey('not a url # x')).toBe('not a url ');
    expect(imageKey('https://cdn.test/a.png?q=1#f')).toBe('https://cdn.test/a.png?q=1');
  });

  it('keeps images whose decoded size is unknown', () => {
    expect(MIN_IMAGE_PX).toBe(80);
    expect(keepDecodedImage(0, 0)).toBe(true);
    expect(keepDecodedImage(-1, 400)).toBe(true);
  });

  it('drops tiny avatars and tracking pixels, keeps real content', () => {
    const t: ImageTile = { key: 'k', url: 'u', name: 'n' };
    expect(t.key).toBe('k');
    expect(keepDecodedImage(79, 600)).toBe(false);
    expect(keepDecodedImage(600, 79)).toBe(false);
    expect(keepDecodedImage(80, 80)).toBe(true);
    expect(keepDecodedImage(400, 300)).toBe(true);
  });
});
