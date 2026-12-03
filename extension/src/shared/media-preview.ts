/**
 * Image preview model for the popup media section. Pure: no DOM, storage or network — the
 * collector produces `{url,kind,text}` items (`background/collect.ts`) and this module turns
 * them into capped, deduped tiles with display names. Decoded-size culling happens in the
 * popup once an image decodes (`keepDecodedImage`), which is what kills avatars/tracking pixels.
 */
import { filenameFromUrl } from './rules';

export const IMAGE_TILE_CAP = 60;
export const MIN_IMAGE_PX = 80;

export interface ImageTile {
  key: string;
  url: string;
  name: string;
  alt?: string;
}

/** Tile identity: the URL without its fragment (fragments point at the same resource). */
export function imageKey(url: string): string {
  try {
    const u = new URL(url);
    u.hash = '';
    return u.href;
  } catch {
    return url.split('#')[0] ?? url;
  }
}

/** Site labels that carry no identification value ("Image 1", "[写真 2]", "Photo 3 of 9"). */
const GENERIC_WORDS = [
  'image',
  'images',
  'img',
  'imagen',
  'imagem',
  'photo',
  'photos',
  'photographie',
  'foto',
  'fotoğraf',
  'picture',
  'pic',
  'thumbnail',
  'thumb',
  'graphic',
  'graphics',
  'media',
  'médias',
  'video',
  'vidéo',
  'vedio',
  'avatar',
  '图片',
  '图像',
  '影像',
  '照片',
  '媒体',
  '视频',
  '動画',
  '写真',
  '画像',
];
const GENERIC_ALT = new RegExp(`^(?:${GENERIC_WORDS.join('|')})(?:\\s*[-–—:]?\\s*\\d{1,4})?(?:\\s+of\\s+\\d{1,4})?$`, 'i');
const BRACKET_PAIRS: Array<[string, string]> = [
  ['[', ']'],
  ['(', ')'],
  ['「', '」'],
  ['【', '】'],
];

/** Collapse whitespace and drop decorative wrapper brackets around a site-supplied label. */
const cleanLabel = (text: string): string => {
  let t = text.replace(/\s+/g, ' ').trim();
  for (const [open, close] of BRACKET_PAIRS) if (t.startsWith(open) && t.endsWith(close)) t = t.slice(1, -1).trim();
  return t;
};

const informative = (label: string): boolean => !!label && !GENERIC_ALT.test(label);

/** Tile display name: the page's own words when they say something useful, otherwise the file name. */
const displayName = (label: string, url: string): string => {
  const source = informative(label) ? label : '';
  return (source || filenameFromUrl(url) || 'image').slice(0, 80);
};

/** Filter to images, dedupe by resolved URL, cap, preserve incoming (DOM) order. */
export function normalizeTiles(items: Array<{ url: string; kind: string; text?: string }>, opts?: { max?: number }): ImageTile[] {
  const max = opts?.max ?? IMAGE_TILE_CAP;
  const out: ImageTile[] = [];
  const seen = new Set<string>();
  for (const it of items) {
    if (it.kind !== 'image') continue;
    let abs: string;
    try {
      // `imageKey` is the single definition of tile identity: same URL minus its fragment.
      abs = new URL(imageKey(it.url)).href;
    } catch {
      continue;
    }
    if (!/^https?:/i.test(abs)) continue;
    if (seen.has(abs)) continue;
    seen.add(abs);
    // Auto-numbered site labels ("[Image 1]") identify nothing at 56 px, so neither the caption nor the tooltip uses them.
    const label = cleanLabel(it.text ?? '');
    const good = informative(label) ? label.slice(0, 200) : '';
    out.push({ key: abs, url: abs, name: displayName(good, abs), ...(good ? { alt: good } : {}) });
    if (out.length >= max) break;
  }
  return out;
}

/** Keep a decoded image when both sides are known and at least `minPx`; unknown sizes stay in. */
export function keepDecodedImage(width: number, height: number, minPx: number = MIN_IMAGE_PX): boolean {
  if (!(width > 0) || !(height > 0)) return true;
  return width >= minPx && height >= minPx;
}
