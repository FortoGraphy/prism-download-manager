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

const displayName = (text: string | undefined, url: string): string => {
  const t = (text ?? '').replace(/\s+/g, ' ').trim();
  return (t || filenameFromUrl(url) || 'image').slice(0, 80);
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
    const alt = (it.text ?? '').replace(/\s+/g, ' ').trim().slice(0, 200);
    out.push({ key: abs, url: abs, name: displayName(it.text, abs), ...(alt ? { alt } : {}) });
    if (out.length >= max) break;
  }
  return out;
}

/** Keep a decoded image when both sides are known and at least `minPx`; unknown sizes stay in. */
export function keepDecodedImage(width: number, height: number, minPx: number = MIN_IMAGE_PX): boolean {
  if (!(width > 0) || !(height > 0)) return true;
  return width >= minPx && height >= minPx;
}
